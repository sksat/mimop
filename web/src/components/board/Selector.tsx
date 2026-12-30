import { useLayoutEffect, useRef, useState } from "react";
import type { Board } from "../../wasm";
import { getBoardInfo } from "../../boards";
import { Icon } from "../Icon";
import pico from "../../assets/board-rp-pico.svg?url";
import pico2 from "../../assets/board-rp-pico2.svg?url";
import xiao from "../../assets/board-xiao-rp2040.svg?url";
import xiao2 from "../../assets/board-xiao-rp2350.svg?url";
import dk from "../../assets/board-nrf52840-dk.svg?url";
import ble from "../../assets/board-xiao-nrf52840.svg?url";
import ch32 from "../../assets/board-xiao-ch32x035.svg?url";
import bluePill from "../../assets/board-blue-pill.svg?no-inline";

const thumbnails = import.meta.glob<string>("../../assets/thumbnails/*.svg", { eager: true, query: "?url", import: "default" });
const images: Partial<Record<Board, string>> = { "nrf52840-dk": dk, "xiao-nrf52840": ble, pico, pico2, "xiao-rp2040": xiao, "xiao-rp2350": xiao2, "xiao-ch32x035": ch32, "blue-pill": bluePill };

export function BoardPicture({id, decoding}: {id: Board; decoding?: "async"}) {
  return <img alt="" decoding={decoding} src={images[id] ?? thumbnails[`../../assets/thumbnails/${id}.svg`]} />;
}

const groups: { name: string; boards: Board[] }[] = [
  { name: "RP2040 and RP2350", boards: ["pico", "pico2", "xiao-rp2040", "xiao-rp2350"] },
  { name: "STM32", boards: ["nucleo-f411re", "nucleo-f446re", "nucleo-l476rg", "nucleo-g071rb", "nucleo-h743zi2", "nucleo-h753zi", "blue-pill"] },
  { name: "WCH", boards: ["xiao-ch32x035"] },
  { name: "Nordic", boards: ["nrf52840-dk", "xiao-nrf52840"] },
  { name: "AVR", boards: ["arduino-uno"] },
];

function shortName(id: Board) {
  return getBoardInfo(id).displayName.replace(/^(Raspberry Pi |Seeeduino |Seeed Studio |Nordic |ST )/, "").replace(/ \(.*\)$/, "");
}

interface BoardSelectorProps {
  board: Board;
  onChange: (board: Board) => void;
  disabled: boolean;
}

export function BoardSelector({ board, onChange, disabled }: BoardSelectorProps) {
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
        <BoardPicture id={board} decoding="async" />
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
          {groups.map(({ name, boards }) => (
            <div key={name} role="group" aria-label={name}>
              <div aria-hidden="true">{name}</div>
              {boards.map(id => (
                <button key={id} role="option" aria-label={getBoardInfo(id).displayName}
                  data-board={id} aria-selected={board === id} tabIndex={-1}
                  onClick={() => { close(); if (id !== board) onChange(id); }}>
                  <BoardPicture id={id} />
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
