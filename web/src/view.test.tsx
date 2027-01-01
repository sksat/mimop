import { render, fireEvent } from "@testing-library/react";
import { expect,it,vi } from "vitest";
import { Board, BoardPicture, parseBoardView } from "@sksat/mimop-component-view";
import panel from "./panel.fixture.json";

it("renders isolated images and interactive headers",()=>{
  const data="data:image/svg+xml;base64,"+btoa('<svg onload="alert(1)"><script/></svg>');
  const view=parseBoardView({...panel,background:{kind:"image",data}});
  const onPin=vi.fn();
  const ui=render(<><Board view={view} input={{enabled:true,onPin}}/><BoardPicture view={view}/></>);
  fireEvent.keyDown(ui.getByRole("button",{name:/PA1:/}),{key:"Enter"});
  expect(onPin.mock.calls[0][0]).toBe(1);
  expect(ui.container.querySelector("script")).toBeNull();
  expect(ui.container.querySelector("img")?.src).toBe(data);
  for(const patch of [{version:2},{background:{kind:"image",data:"https://example.org"}},{pins:[panel.pins[0],panel.pins[0]]}])
    expect(()=>parseBoardView({...panel,...patch})).toThrow();
});

it("distinguishes pin 64 from pins zero and 32",async()=>{
  const {readPinState}=await import("@sksat/mimop-component-view/data");
  const gpio={pinCount:114,outputLo:0,outputEnableLo:0,upper:[1,2],upperEnable:[1,2]};
  for(const pin of [0,32,63,64,97]) expect(readPinState(gpio,pin).out).toBe(pin===64||pin===97);
});
