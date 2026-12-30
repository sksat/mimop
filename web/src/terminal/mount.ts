import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";
import { connectInput } from "./input";
import { connectOutput } from "./write";
import type { TerminalPort } from "./session";

export const keyboardHelp = "Tab moves focus. Ctrl+M toggles sending Tab to the terminal.";

export function mountTerminal(
  host: HTMLElement, port: TerminalPort, label: string,
  send: ((bytes: Uint8Array) => void) | undefined,
  resize: (size: string) => void,
) {
  const style = getComputedStyle(host);
  const property = (name: string) => style.getPropertyValue(name).trim();
  const term = new Terminal({
    cols: 80,
    fontSize: parseFloat(property("--term-size")),
    fontFamily: property("--font-mono"),
    theme: { background: property("--term-bg"), foreground: property("--term-fg"), cursor: property("--term-fg"), overviewRulerBorder: property("--term-bg") },
    overviewRuler: { width: 6 },
    cursorInactiveStyle: "outline",
    convertEol: true,
    disableStdin: !send,
    scrollback: 1000,
  });
  const fit = new FitAddon();
  term.loadAddon(fit);
  connectInput(term, send);
  term.open(host);
  // xterm also assigns the workbench's outer panel class to its own root.
  term.element!.classList.remove("terminal");
  term.textarea!.setAttribute("aria-label", label + " terminal");
  term.textarea!.setAttribute("aria-description", keyboardHelp);
  function follow() {
    if (host.dataset.covered === "true") return;
    const buffer = term.buffer.active;
    port.follow(buffer.viewportY === buffer.baseY);
  }
  term.onScroll(follow);
  let disposed = false;
  function measure() {
    if (disposed || !host.clientWidth || !host.clientHeight) return;
    const size = parseFloat(property("--term-size"));
    if (term.options.fontSize !== size) term.options.fontSize = size;
    const screen = host.querySelector(".xterm-screen");
    const cell = (screen?.getBoundingClientRect().height ?? 0) / term.rows;
    // xterm multiplies the font's bounding box, not its CSS font size.
    if (cell && Math.abs(cell - size * 1.36) >= 1) {
      term.options.lineHeight = Math.max(1, term.options.lineHeight! * size * 1.36 / cell);
    }
    const dims = fit.proposeDimensions();
    if (!dims || !Number.isFinite(dims.cols) || !Number.isFinite(dims.rows)) return;
    const cols = Math.min(80, dims.cols);
    const rows = Math.max(1, Math.min(dims.rows, Math.floor(host.clientHeight / (size * 1.36))));
    if (term.cols !== cols || term.rows !== rows) term.resize(cols, rows);
    resize(term.cols + " × " + term.rows);
  }
  const observer = new ResizeObserver(measure);
  observer.observe(host);
  measure();
  void document.fonts.ready.then(measure);
  const disconnect = connectOutput(port, term);
  return {
    follow,
    focus: () => term.focus(),
    selection: () => term.getSelection(),
    dispose() {
      disposed = true;
      observer.disconnect();
      disconnect();
      term.dispose();
    },
  };
}
