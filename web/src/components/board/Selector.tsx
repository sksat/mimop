import { useLayoutEffect, useRef, useState } from "react";
import type { Board } from "../../wasm";
import { drawingFor, registeredIds } from "../../nativeBoard";
import { getBoardInfo } from "../../boards";
import { Icon } from "../Icon";
import { BoardPicture } from "@sksat/mimop-component-view";

const groups: { name: string; boards: Board[] }[] = [
  { name: "RP2040 and RP2350", boards: ["pico", "pico2", "xiao-rp2040", "xiao-rp2350"] },
  { name: "STM32", boards: ["nucleo-f411re", "nucleo-f446re", "nucleo-l476rg", "nucleo-g071rb", "nucleo-h743zi2", "nucleo-h753zi", "blue-pill"] },
  { name: "WCH", boards: ["xiao-ch32x035"] },
  { name: "Nordic", boards: ["nrf52840-dk", "xiao-nrf52840"] },
  { name: "AVR", boards: ["arduino-uno"] },
];

function Picture({ board }: { board: Board }) {
  const drawing = drawingFor(board);
  return drawing && <BoardPicture {...drawing} decoding="async" />;
}

function shortName(id: Board) {
  return getBoardInfo(id).displayName.replace(/^(Raspberry Pi |Seeed Studio |Nordic |ST )/, "").replace(/ \(.*\)$/, "");
}

interface BoardSelectorProps {
  board: Board;
  onChange: (board: Board) => void;
  disabled: boolean;
}

export function BoardSelector({ board, onChange, disabled }: BoardSelectorProps) {
  const registered = registeredIds();
  const button = useRef<HTMLButtonElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState(false);

  useLayoutEffect(() => {
    const menu = list.current;
    if (!menu) return;
    menu.showPopover?.();
    menu.querySelector<HTMLElement>('[aria-selected="true"]')?.focus();
    const images = [...menu.querySelectorAll("img")];
    void Promise.allSettled(images.map(img => img.decode?.())).then(() => {
      menu.dataset.ready = "true";
    });
    const dismiss = (event: Event) => {
      const target = event.target as Node;
      if (!menu.contains(target) && !button.current?.contains(target)) setOpen(false);
    };
    document.addEventListener("pointerdown", dismiss);
    document.addEventListener("focusin", dismiss);
    return () => {
      document.removeEventListener("pointerdown", dismiss);
      document.removeEventListener("focusin", dismiss);
    };
  }, [open, disabled]);

  function close() {
    setOpen(false);
    button.current?.focus();
  }

  return (
    <>
      <button id="board-select" className="toolbar-field" ref={button} disabled={disabled}
        aria-label={`Board: ${getBoardInfo(board).displayName}`} aria-haspopup="listbox"
        aria-expanded={open && !disabled} data-board={board} onClick={() => setOpen(!open)}>
        <Picture board={board} />
        <small>Board</small><span>{shortName(board)}</span><Icon name="down" />
      </button>
      {open && !disabled && (
        <div className="popup board-picker" popover={typeof HTMLElement.prototype.showPopover === "function" ? "manual" : undefined} role="listbox" aria-label="Boards" ref={list}
          onKeyDown={event => {
            if (event.key === "Escape") {
              event.preventDefault();
              close();
              return;
            }
            const options = [...event.currentTarget.querySelectorAll<HTMLButtonElement>('[role="option"]')];
            const index = options.indexOf(event.target as HTMLButtonElement);
            const next: Record<string, number> = {
              ArrowRight: index + 1, ArrowDown: index + 1, ArrowLeft: index - 1, ArrowUp: index - 1,
              Home: 0, End: options.length - 1,
            };
            if (Object.hasOwn(next, event.key)) {
              event.preventDefault();
              options.at(next[event.key] % options.length)?.focus();
            }
          }}>
          {(registered.length ? [{ name: "Connected", boards: registered }, ...groups] : groups).map(({ name, boards }) => (
            <div key={name} role="group" aria-label={name}>
              <div aria-hidden="true">{name}</div>
              {boards.map(id => (
                <button key={id} role="option" aria-label={getBoardInfo(id).displayName}
                  data-board={id} aria-selected={board === id} tabIndex={-1}
                  onClick={() => { close(); if (id !== board) onChange(id); }}>
                  <Picture board={id} />
                  {shortName(id)}
                </button>
              ))}
            </div>
          ))}
        </div>
      )}
    </>
  );
}
