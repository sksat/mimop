import { useContext } from "react";
import { ComponentPins } from "./ComponentPins";
import { BoardButton } from "./BoardButton";
import { pinButtonProps, type BoardInput } from "./pinInput";
import { readPinState } from "./pinState";
import type { BoardState } from "./Board";

export interface InventoryPin {
  name:string; gpio:number; port:string; aliases:string[]; kind:"gpio";
}
export function outline(name:string, pins:InventoryPin[], count:number, buttons:string[]) {
  const rows = new Map<string,number>();
  const placed = pins.map(pin=>{
    const row = rows.get(pin.port) ?? 0;
    rows.set(pin.port,row+1);
    const column = [...rows.keys()].indexOf(pin.port);
    return {...pin, side:"left", number:"", at:{x:4+column*19,y:19+row*5}};
  });
  return {name,size:{width:Math.max(38,rows.size*19,buttons.length*12+count*5+4),height:22+Math.max(0,...rows.values())*5},
    pins:placed,background:{color:"#176b50"},
    leds:Array.from({length:count},(_,index)=>({index,color:"#ff4545",at:{x:4+index*5,y:10}})),
    buttons:buttons.map((name,i)=>({name,at:{x:4+count*5+i*12,y:7},size:{width:10,height:6}}))};
}

export function Outline({view,state,input}:{view:ReturnType<typeof outline>;state?:BoardState;input?:BoardInput}) {
  const marks = useContext(ComponentPins);
  const {width,height}=view.size;
  const rgb=state?.ledRgb;
  const mask=state?.ledMask ?? (rgb ? +rgb.r+2*+rgb.g+4*+rgb.b : Number(state?.ledOn));
  return <div className="pico-board-svg"><svg viewBox={`0 0 ${width} ${height}`} aria-label={view.name} width="100%" fontSize={2.7} fill="white">
    <rect width={width} height={height} rx={2} fill={view.background.color}/>
    <text x={3} y={4}>{view.name}</text>
    {view.pins.map(({name,at,gpio,side,number},i)=>{
      const {out,oe}=readPinState(state?.gpio,gpio);
      const mark=marks.get(name);
      const right=side==="right";
      return <g key={i} transform={`translate(${at.x} ${at.y})`} {...pinButtonProps(input,gpio,name)}>
        <title>{[number,name,mark?.signal].filter(Boolean).join(" ")}</title>
        <circle r={1.7} stroke={mark?"cyan":"#eac073"} strokeWidth={0.5} fill={oe?(out?"#ff5656":"#469aff"):"#152528"}/>
        <text x={right?-3:3} y={1} textAnchor={right?"end":"start"}>{name}</text>
      </g>;
    })}
    {view.leds.map(({index,color,at})=><circle key={index} cx={at.x} cy={at.y} r={1.7} fill={mask & (1<<index)?color:"#373737"} stroke={color} strokeWidth={0.3}/>)}
    {view.buttons.map(({name,at,size})=><BoardButton key={name} input={input} action={name} box={[at.x,at.y,size.width,size.height]}>
      <rect {...at} {...size} rx={1} fill="#28313b"/><text x={at.x+size.width/2} y={at.y+size.height/2+1} textAnchor="middle">{name}</text>
    </BoardButton>)}
  </svg></div>;
}
