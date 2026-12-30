import { dump, hexRow, viewport } from "./hex";
import type { TerminalPort } from "./session";

export function mountHex(host: HTMLElement, port: TerminalPort) {
  const spacer = document.createElement("div");
  const ruler = document.createElement("span");
  ruler.className = "hex-ruler";
  host.append(spacer, ruler);
  const rows = new Map<number, HTMLElement>();
  let frame: number | undefined;
  let width = 8;
  let first = 0;
  let line = 1;
  let anchor: number | undefined;
  let fraction = 0;

  function render() {
    frame = undefined;
    width = host.clientWidth >= (78 * ruler.getBoundingClientRect().width || Infinity) ? 16 : 8;
    line = parseFloat(getComputedStyle(host).lineHeight) || 16;
    const visible = Math.ceil(host.clientHeight / line) + 1;
    const view = viewport(port.position, port.limit, width, visible, anchor);
    first = view.first;
    spacer.style.height = view.total * line + "px";
    const end = view.start + view.count * width;
    for (const [offset, row] of rows) {
      if (offset < view.start || offset >= end || offset % width) {
        row.remove();
        rows.delete(offset);
      }
    }
    for (let offset = view.start; offset < end; offset += width) {
      let row = rows.get(offset);
      if (!row) {
        row = document.createElement("div");
        row.append(document.createElement("span"), document.createTextNode(""), document.createElement("span"));
        rows.set(offset, row);
        const next = spacer.children[(offset - view.start) / width];
        spacer.insertBefore(row, next ?? null);
      }
      row.style.top = (offset / width - first) * line + "px";
      hexRow(port, offset, width).forEach((part, index) => {
        const node = row.childNodes[index];
        if (node.textContent !== part) node.textContent = part;
      });
    }
    host.scrollTop = anchor === undefined ? view.total * line :
      (Math.max(0, Math.floor(anchor / width) - first) + fraction) * line;
  }

  function schedule() {
    frame ??= requestAnimationFrame(render);
  }
  function scroll() {
    const bottom = host.scrollHeight - host.clientHeight - host.scrollTop <= 1;
    const top = host.scrollTop / line;
    anchor = bottom ? undefined : (first + Math.floor(top)) * width;
    fraction = top % 1;
    port.follow(bottom);
    schedule();
  }
  const observer = new ResizeObserver(schedule);
  observer.observe(host);
  observer.observe(ruler);
  host.addEventListener("scroll", scroll);
  const unsubscribe = port.subscribe(schedule);
  port.follow(true);
  render();
  return {
    copy() {
      const selection = window.getSelection();
      if (selection && !selection.isCollapsed && host.contains(selection.anchorNode) && host.contains(selection.focusNode)) {
        return selection.toString();
      }
      return dump(port, width);
    },
    dispose() {
      unsubscribe();
      observer.disconnect();
      host.removeEventListener("scroll", scroll);
      if (frame !== undefined) cancelAnimationFrame(frame);
      host.replaceChildren();
    },
  };
}
