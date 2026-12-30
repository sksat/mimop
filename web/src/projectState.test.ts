import { expect, it } from "vitest";
import { changed } from "./projectState";

it("compares project contents, ignoring firmware alone on a blank board", () => {
  const blank = {board:"pico", components:[], moves:"", draft:"", seed:"0", bytes:undefined};
  const saved = {...blank, bytes:Uint8Array.of(1)};
  expect(changed(blank,saved,true)).toBe(false);
  expect(changed(saved,{...saved, bytes:Uint8Array.of(1)},false)).toBe(false);
  for (const edit of [{board:"pico2"},{components:["button"]},{moves:"board"},{draft:"a"},{seed:"42"},{bytes:Uint8Array.of(2)}])
    expect(changed(saved,{...saved,...edit},false)).toBe(true);
});
