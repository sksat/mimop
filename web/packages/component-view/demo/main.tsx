import { useEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import styles from "@sksat/mimop-component-view/component-view.css?inline";
import { createRoot } from "react-dom/client";
import { Board, boards, Display, Joystick, Led, PushButton, type BoardState } from "@sksat/mimop-component-view";
import "@sksat/mimop-component-view/component-view.css";
import "./demo.css";

function Screen({ on }: { on?: boolean }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const ctx = canvas.current!.getContext("2d")!;
    ["#43bfac", "#f6ce5d", "#fc7450", "#955de2", "#467bea"].forEach((color, i) => {
      ctx.fillStyle = color;
      ctx.fillRect(i * 48, 0, 48, 240);
    });
    ctx.fillStyle = "#101b29";
    ctx.fillRect(0, 86, 240, 68);
    ctx.font = "bold 28px monospace";
    ctx.fillStyle = "white";
    ctx.fillText("ST7789", 69, 130);
  }, []);
  return <Display ref={canvas} on={on} />;
}

// Each imported SVG has its own gradients, style rules and pad IDs.
function Drawing({ children }: { children: ReactNode }) {
  const [root, setRoot] = useState<ShadowRoot>();
  return <div ref={node => {
    if (node && !node.shadowRoot) setRoot(node.attachShadow({ mode: "open" }));
  }}>
    {root && createPortal(<>
      <style>{styles}</style>
      <style>{`
        .pico-board-svg svg { max-height: 580px; }
        .pico-board-footer { margin-top: .75rem; }
        .btn { padding: .5rem; border: 1px solid var(--line-strong); border-radius: .4rem; }
      `}</style>
      {children}
    </>, root)}
  </div>;
}

export function Gallery() {
  const [dark, setDark] = useState(false);
  const [on, setOn] = useState(true);
  const [enabled, setEnabled] = useState(true);
  const [last, report] = useState("Press a pin or button");
  useEffect(() => {
    document.documentElement.dataset.theme = dark ? "dark" : "light";
  }, [dark]);
  const state: BoardState = { ledOn: on, ledMask: on ? 15 : 0, ledRgb: { r: on, g: false, b: on }, displayOn: on };
  const change = (id: string) => (name: string, down: boolean) => report(id + " · " + name + (down ? " down" : " up"));
  return <>
    <header>
      <h1>mimop <span>Component gallery</span></h1>
      <label><input type="checkbox" checked={dark} onChange={() => setDark(!dark)} /> Dark</label>
      <label><input type="checkbox" checked={on} onChange={() => setOn(!on)} /> LEDs</label>
      <label><input type="checkbox" checked={enabled} onChange={() => setEnabled(!enabled)} /> Inputs</label>
      <output aria-label="Last input">{last}</output>
    </header>
    <section aria-label="External components">
      <Screen on={state.displayOn} />
      <Joystick name="Stick" disabled={!enabled} onChange={change("Stick")} />
      <PushButton name="Fire" disabled={!enabled} onChange={change("Fire")} />
      <Led name="Status" on={on} />
    </section>
    <main>
      {boards.map(({ id, displayName }) => <article id={id} key={id}>
        <h2>{displayName}</h2>
        <Drawing><Board id={id} state={state} input={{
          enabled, buttons: ["B1", "B2", "B3", "B4", "B", "R", "SW1"],
          onPin: (_, label) => report(id + " · " + label),
          onButton: change(id),
          onReset: () => report(id + " · RESET"),
        }} /></Drawing>
      </article>)}
    </main>
  </>;
}

const image = new URLSearchParams(location.search).get("board");
const selected = boards.find(board => board.id === image);
createRoot(document.getElementById("root")!).render(
  selected ? <article id={selected.id}><Board id={selected.id} state={{ ledOn: false }} /></article> : <Gallery />,
);
