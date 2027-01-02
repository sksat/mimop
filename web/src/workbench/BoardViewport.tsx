import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { ViewOptionsSlot } from "@sksat/mimop-component-view";
import { constrain, fitDrawing, fitInto, toSurface, zoomAt, type Point, type Size, type View } from "./boardView";
import { around } from "./wiring";
import { BOARD, type Arrangement } from "./arrangement";
import { boardAnchors, COLORS, placeComponents, movedId, type PlacedScene } from "./componentsView";
import { networkPaths, type WireEnd } from "./networkWiring";

const origin = { x: 0, y: 0 };
const identity = { ...origin, scale: 1 };
const toCentre = (point: Point, scale: number): View => ({ x: -point.x * scale, y: -point.y * scale, scale });
const LAYOUT = ".component, [data-wire]";

function gesture(points: Map<number, Point>) {
  const [a, b = a] = points.values();
  return { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2, distance: Math.hypot(a.x - b.x, a.y - b.y) };
}

/** A board of a network, which is drawn in the element with its `id` as `data-member`. */
export interface Place { id: string; arrangement: Arrangement }
/** What connects boards: pins as [id of the board, pin], or the Ethernet connectors of boards. */
export interface Links { wires: [string, string][][]; cables: string[][] }

/** A board and its components on the surface. */
interface Piece {
  id?: string;
  arrangement: Arrangement;
  art: HTMLElement;
  status: HTMLElement | null;
  components: HTMLElement | null;
  correction: number;
  /** The centre of the board as the page lays it out. */
  center: Point;
  /** Where the scene of this piece lies. */
  at: Point;
  size: { width: number; height: number };
  scene: PlacedScene;
}
const empty: PlacedScene = { width: 0, height: 0, board: origin, components: origin, content: { ...origin, width: 0, height: 0 } };
/** Between two boards, with room for wires and labels. */
const BETWEEN = 120;
/** The height of the name over a board. */
const NAME = 40;

export function BoardViewport({ board, inactive, children, views, arrangement, places, links }: {
  views: Map<string, View>; arrangement: Arrangement; board: string; inactive: boolean; children: ReactNode;
  places?: Place[]; links?: Links;
}) {
  const surface = useRef<HTMLDivElement>(null);
  const controls = useRef<HTMLDivElement>(null);
  const [slot, setSlot] = useState<HTMLElement | null>(null);

  useLayoutEffect(() => {
    const root = surface.current!;
    const buttons = controls.current;
    const pieces = (places ?? [{ id: undefined, arrangement }]).flatMap(({ id, arrangement }): Piece[] => {
      const part = id === undefined ? root : root.querySelector(`[data-member="${CSS.escape(id)}"]`);
      const art = part?.querySelector<HTMLElement>(".pico-board-svg-wrapper");
      return art ? [{
        id, arrangement, art, status: art.nextElementSibling as HTMLElement | null,
        components: part!.querySelector<HTMLElement>(".connected-components"),
        correction: 1, center: origin, at: origin, size: { width: 0, height: 0 }, scene: empty,
      }] : [];
    });
    if (!pieces.length || !buttons || inactive) return;
    const overlay = root.querySelector<SVGSVGElement>(".network-wires");
    const restore = buttons.querySelector<HTMLElement>(".layout-reset")!;
    const percent = buttons.querySelector("button.board-scale")!;
    const controller = new AbortController();
    const { signal } = controller;
    let view = identity;
    let width = 0, height = 0;
    let scene: Size = { width: 0, height: 0 };
    let key = board;
    let center = origin;
    let fit = identity;

    function draw(next: View, manual = true) {
      view = constrain(next, width, height, scene.width, scene.height);
      if (manual && scene.width && scene.height) views.set(key, view);
      for (const { art, status, components, correction, center: own, at, scene } of pieces) {
        const place = ({ x, y }: Point) => {
          const p = toSurface(view, { x: at.x + x, y: at.y + y });
          return { x: p.x + center.x - own.x, y: p.y + center.y - own.y };
        };
        const p = place(scene.board);
        art.style.transform = `translate(${p.x}px, ${p.y}px) scale(${view.scale * correction})`;
        art.style.setProperty("--drawing-scale", String(view.scale * correction));
        if (status) {
          const grown = (view.scale * correction - 1) * art.offsetHeight / 2;
          status.style.transform = `translate(${p.x}px, ${p.y + grown}px)`;
        }
        if (components) {
          const p = place(scene.components);
          components.style.transform = `translate(${p.x}px, ${p.y}px) scale(${view.scale})`;
        }
      }
      if (overlay) overlay.style.transform = `translate(${view.x}px, ${view.y}px) scale(${view.scale})`;
      const label = Math.round(view.scale * 100) + "%";
      if (percent.textContent !== label) percent.textContent = label;
      root.dispatchEvent(new Event("boardmove", { bubbles: true }));
    }

    /** Measures one board and lays out its components. Returns the scale at which it fits alone. */
    function measurePiece(piece: Piece) {
      const { art, components, arrangement } = piece;
      const bounds = root.getBoundingClientRect();
      const svg = art.querySelector<SVGSVGElement>("svg[viewBox]")!;
      const vb = svg.viewBox?.baseVal;
      const unit = vb ? Math.min(svg.clientWidth / vb.width, svg.clientHeight / vb.height) : 1;
      if (!unit || !Number.isFinite(unit)) return undefined;
      const labels = Array.from(art.querySelectorAll("[data-pin-name]"));
      const fonts = labels.map(el => Number(el.getAttribute("font-size"))).sort((a, b) => a - b);
      const tag = Number(labels[0]?.parentElement?.querySelector("rect")?.getAttribute("height") ?? 0);
      const drawing = fitDrawing(width, unit, vb?.width ?? art.offsetWidth, vb?.height ?? art.offsetHeight,
        fonts[Math.floor(fonts.length / 2)], tag, svg.matches(".nucleo-144"));
      piece.correction = drawing.correction;
      piece.size = drawing;
      piece.scene = { ...drawing, board: origin, components: origin, content: { ...origin, width: drawing.width, height: drawing.height } };
      if (!components || components.hidden) return drawing.fit;
      components.style.left = piece.center.x - bounds.left + "px";
      components.style.top = piece.center.y - bounds.top + "px";
      piece.scene = placeComponents(art, components, drawing, arrangement);
      return undefined;
    }

    /** Puts the boards next to each other, or where the project and the user want them. */
    function arrange() {
      const given = pieces.every(({ arrangement }) => arrangement.at[BOARD]);
      let x = 0;
      for (const piece of pieces) {
        const { arrangement, components, scene: { board, content } } = piece;
        const at = arrangement.at[BOARD];
        // The moves of a board with components are part of its scene.
        const move = components && !components.hidden ? origin : arrangement.moves.get(BOARD) ?? origin;
        piece.at = given ? { x: at.x - board.x + move.x, y: at.y - board.y + move.y }
          : { x: x + content.width / 2 - content.x + move.x, y: -content.y + move.y };
        x += content.width + BETWEEN;
      }
    }
    const areaOf = ({ at, scene: { content } }: Piece) =>
      ({ x: at.x + content.x, y: at.y + content.y - NAME / 2, width: content.width, height: content.height + NAME });

    function connect() {
      if (!overlay || !links) return;
      const areas = new Map(pieces.map(piece => [piece.id, { piece, box: areaOf(piece) }]));
      const shift = ({ at, scene }: Piece, { x, y }: Point) => ({ x: at.x + scene.board.x + x, y: at.y + scene.board.y + y });
      function pin([id, name]: [string, string]): WireEnd[] {
        const area = areas.get(id);
        const mark = area?.piece.art.querySelector<SVGElement>(`[data-member-pin="${CSS.escape(name)}"]`) ??
          area?.piece.art.querySelector<SVGElement>(`[data-wire="${CSS.escape(name)}"]`);
        const anchor = area && boardAnchors(area.piece.art, area.piece.size).anchors.get(mark?.dataset.wire ?? name);
        return area && anchor ? [{ ...shift(area.piece, anchor), side: anchor.side, box: area.box }] : [];
      }
      function jack(id: string): WireEnd[] {
        const area = areas.get(id);
        const box = area?.piece.art.querySelector("[data-jack]")?.getBoundingClientRect();
        if (!area || !box) return [];
        const art = area.piece.art.getBoundingClientRect(), scale = art.height / area.piece.size.height;
        return [{ box: area.box, side: "bottom", ...shift(area.piece, {
          x: (box.left + box.width / 2 - art.left - art.width / 2) / scale,
          y: (box.bottom - art.top - art.height / 2) / scale,
        }) }];
      }
      const pairs = (ends: WireEnd[]) => ends.slice(1).map((end, i): [WireEnd, WireEnd] => [ends[i], end]);
      const lines = [
        ...links.wires.flatMap((wire, index) => pairs(wire.flatMap(pin)).map(ends => ({ ends, colour: COLORS[index % COLORS.length], kind: "wire" }))),
        ...links.cables.flatMap(cable => pairs(cable.flatMap(jack)).map(ends => ({ ends, colour: "#2564ad", kind: "cable" }))),
      ];
      const paths = networkPaths(lines.map(({ ends }) => ends));
      const names = pieces.map(({ id, at, scene: { board, content } }) => {
        const name = document.createElementNS("http://www.w3.org/2000/svg", "text");
        name.setAttribute("x", String(at.x + board.x));
        name.setAttribute("y", String(at.y + content.y - content.height / 2 - 14));
        name.textContent = id!;
        return name;
      });
      const box = root.getBoundingClientRect();
      overlay.style.left = center.x - box.left + "px";
      overlay.style.top = center.y - box.top + "px";
      overlay.replaceChildren(...names, ...lines.flatMap(({ colour, kind }, index) => ["casing", "wire"].map(name => {
        const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
        path.setAttribute("class", name);
        path.setAttribute("data-kind", kind);
        path.setAttribute("d", paths[index]);
        if (name === "wire") path.setAttribute("stroke", colour);
        return path;
      })));
    }

    function measure() {
      if (!root.clientWidth || pieces.some(({ art }) => !art.offsetHeight)) return;
      const bounds = root.getBoundingClientRect();
      pieces.forEach((piece, index) => {
        const { art, at, scene } = piece;
        const box = art.getBoundingClientRect();
        const p = toSurface(view, { x: at.x + scene.board.x, y: at.y + scene.board.y });
        const own = { x: box.left + box.width / 2 - p.x, y: box.top + box.height / 2 - p.y };
        // The boards are drawn from the centre of the first one.
        piece.center = index ? { x: own.x + piece.center.x - center.x, y: own.y + piece.center.y - center.y } : own;
      });
      center = pieces[0].center;
      width = root.clientWidth;
      height = 2 * (center.y - bounds.top);
      const fits = pieces.map(measurePiece);
      const moved = pieces.some(({ arrangement }) => arrangement.moves.size);
      key = board;
      if (pieces.length === 1 && !places) {
        const [{ scene: own, components }] = pieces;
        scene = own;
        fit = fits[0] ? { ...origin, scale: fits[0] } : toCentre(own.content, Math.max(0.01, fitInto(own.content, width, height)));
        restore.hidden = fits[0] !== undefined || !moved;
        if (fits[0] === undefined && components) key = `${board}+components:${components.dataset.layout ?? ""}`;
      } else {
        arrange();
        connect();
        const ways = overlay?.getBBox?.();
        const content = around([...pieces.map(areaOf), ...(ways?.width ? [{ x: ways.x + ways.width / 2, y: ways.y + ways.height / 2, width: ways.width, height: ways.height }] : [])]);
        scene = { width: Math.abs(content.x) * 2 + content.width, height: Math.abs(content.y) * 2 + content.height };
        fit = toCentre(content, Math.max(0.01, fitInto(content, width, height)));
        restore.hidden = !moved;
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
    for (const { art } of pieces) observer?.observe(art);
    changes.observe(root, { attributes: true, childList: true, subtree: true, attributeFilter: ["viewBox", "data-pinout", "data-wire", "data-linked", "data-x", "data-y", "data-layout", "hidden"] });

    function command(name: string) {
      switch (name) {
        case "+": case "=": draw(zoomAt(view, origin, 1.25)); break;
        case "-": draw(zoomAt(view, origin, 0.8)); break;
        case "0": views.delete(key); draw(fit, false); break;
        case "layout": for (const { arrangement } of pieces) arrangement.reset(); views.clear(); measure(); break;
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
      const piece = pieces.find(({ art, components }) => art.contains(target) || components?.contains(target));
      if (!piece || (!places && (!piece.components || piece.components.hidden))) return undefined;
      const { art } = piece;
      const component = target.closest<HTMLElement>(".component");
      if (component || !art.contains(target)) return component ?? undefined;
      // Without background around the board, a drag has to move the view.
      const box = art.getBoundingClientRect();
      return box.width < width || box.height < height ? art : undefined;
    }
    function move(element: HTMLElement, x: number, y: number) {
      // Keep the view although the size of the scene changes.
      views.set(key, view);
      const { arrangement } = pieces.find(({ art, components }) => art === element || components?.contains(element))!;
      arrangement.move(movedId(element), {x:x/view.scale,y:y/view.scale});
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
      if (!(pieces.some(({ art }) => art.contains(target)) || target.matches(".connected-components button")) || !target.matches(":focus-visible")) return;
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
      for (const { art, status, components } of pieces) {
        for (const element of [art, status, components]) if (element) element.style.transform = "";
      }
    };
  }, [board, inactive, views, arrangement, places, links]);

  return <>
    <div ref={surface} className="board-scroll" inert={inactive} tabIndex={0} role="region" aria-label="Board drawing">
      <ViewOptionsSlot value={slot}>{children}</ViewOptionsSlot>
      {links && <svg className="component-wires network-wires" aria-hidden="true" />}
    </div>
    {!inactive && <div ref={controls} className="board-zoom">
      {/* The wires of a network end at the names of the pins, so these stay. */}
      <div ref={setSlot} className="board-view-options" hidden={!!places} />
      <button data-command="-" className="zoom-step" aria-label="Zoom out">−</button>
      <button data-command="reset" className="board-scale" title="Reset to 100%">100%</button>
      <button data-command="+" className="zoom-step" aria-label="Zoom in">+</button>
      <button data-command="0">Fit</button>
      <div className="connected-components-commands">
        <button data-command="layout" className="layout-reset" hidden>Reset layout</button>
      </div>
    </div>}
  </>;
}
