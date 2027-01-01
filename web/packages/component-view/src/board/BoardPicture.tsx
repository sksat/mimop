import { Outline } from "./Outline";
import type { BoardView } from "./view.js";
import type { BoardId as Board } from "./catalog.js";
import picoW from "./assets/board-rp-pico-w.svg?url";
import pico from "./assets/board-rp-pico.svg?url";
import pico2 from "./assets/board-rp-pico2.svg?url";
import xiao from "./assets/board-xiao-rp2040.svg?url";
import xiao2 from "./assets/board-xiao-rp2350.svg?url";
import dk from "./assets/board-nrf52840-dk.svg?url";
import ble from "./assets/board-xiao-nrf52840.svg?url";
import ch32 from "./assets/board-xiao-ch32x035.svg?url";
import bluePill from "./assets/board-blue-pill.svg?url";

const thumbnails = import.meta.glob<string>(["./assets/thumbnails/*.svg", "./assets/edge/*.svg"], { eager: true, query: "?url", import: "default" });
const images: Partial<Record<Board, string>> = { "pico-w": picoW, "nrf52840-dk": dk, "xiao-nrf52840": ble, pico, pico2, "xiao-rp2040": xiao, "xiao-rp2350": xiao2, "xiao-ch32x035": ch32, "blue-pill": bluePill };

export function BoardPicture({id, decoding,view}: ({id:Board;view?:BoardView}|{id?:never;view:BoardView}) & {decoding?:"async"}) {
  if(view) return <div className="board-picture" aria-hidden="true"><Outline view={view}/></div>;
  const picture = id && (images[id] ?? thumbnails[`./assets/thumbnails/${id}.svg`] ?? thumbnails[`./assets/edge/${id}.svg`]);
  return picture ? <img alt="" decoding={decoding} src={picture} /> : null;
}
