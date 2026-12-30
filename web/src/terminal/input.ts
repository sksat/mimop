import type { IDisposable, Terminal } from "@xterm/xterm";

const forwardReplies = false;

export function connectInput(term: Terminal, send?: (data: Uint8Array) => void) {
  // In xterm 6, coreService signals user input synchronously before onData.
  // The public event alone cannot distinguish a paste from an identical CPR.
  const { coreService } = (term as unknown as {
    _core: { coreService: { isCursorInitialized: boolean; onUserInput(listener: () => void): IDisposable } };
  })._core;
  // Show the idle cursor without focusing the terminal on firmware load.
  coreService.isCursorInitialized = true;
  const encoder = new TextEncoder();
  let user = false;
  coreService.onUserInput(() => { user = true; });
  term.onData(data => {
    const forward = user || forwardReplies;
    user = false;
    if (forward) send?.(encoder.encode(data));
  });
  let captureTab = false;
  term.attachCustomKeyEventHandler(event => {
    if (event.ctrlKey && !event.altKey && !event.metaKey && event.key.toLowerCase() === "m") {
      if (event.type === "keydown" && !event.repeat) captureTab = !captureTab;
      event.preventDefault();
      return false;
    }
    if (event.key === "Tab") return captureTab;
    if (event.key === "c" && event.ctrlKey && term.hasSelection()) return false;
    return true;
  });
}
