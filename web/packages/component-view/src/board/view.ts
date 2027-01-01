interface Point { x:number; y:number }
interface Size { width:number; height:number }
interface Box { at:Point; size:Size }
export interface BoardView {
  version:1;
  name:string;
  size:Size;
  background:{kind:"outline";color:string}|{kind:"image";data:string};
  pins:{name:string;gpio?:number;kind:"gpio"|"ground"|"power";at:Point;number:string;side:"left"|"right"}[];
  leds:{index:number;color:string;shape:"circle"|"square";at:Point}[];
  buttons:(Box & {name:string})[];
  connectors:(Box & {kind:"usb"|"rj45"})[];
  uarts:{port:number;label?:string}[];
}

const label=(s:string)=>typeof s==="string"&&s.trim().length>0&&new TextEncoder().encode(s).length<=64&&!/\p{Cc}/u.test(s);
const color=(s:string)=>typeof s==="string"&&/^#[\da-f]{6}$/i.test(s);
const index=(n:unknown,max:number)=>typeof n==="number"&&Number.isInteger(n)&&n>=0&&n<max;
const size=(s:Size)=>[s.width,s.height].every(n=>Number.isFinite(n)&&n>=0.1&&n<=500);

export function parseBoardView(value:unknown):BoardView {
  const v=value as BoardView;
  if(v.version!==1||!label(v.name)||!size(v.size)) throw Error("Invalid board version, name or size");
  const b=v.background;
  if(!(b.kind==="outline"&&color(b.color)||b.kind==="image"&&typeof b.data==="string"&&b.data.length<=349550&&
    /^data:image\/(svg\+xml|png);base64,[A-Za-z0-9+/=]+$/.test(b.data)&&b.data.split(",")[1].length%4===0)) throw Error("Invalid board background");
  const point=(p:Point)=>Number.isFinite(p.x)&&Number.isFinite(p.y)&&p.x>=0&&p.y>=0&&p.x<=v.size.width&&p.y<=v.size.height;
  const box=(p:Box)=>point(p.at)&&size(p.size)&&p.at.x+p.size.width<=v.size.width&&p.at.y+p.size.height<=v.size.height;
  function list<T>(items:T[],max:number,key:keyof T,valid:(item:T)=>boolean){
    if(!Array.isArray(items)||items.length>max||!items.every(valid)||new Set(items.map(i=>i[key])).size!==items.length)
      throw Error("Invalid board item: "+String(key));
  }
  list(v.pins,256,"name",p=>label(p.name)&&label(p.number)&&point(p.at)&&["left","right"].includes(p.side)&&
    (p.kind==="gpio"?index(p.gpio,256):["power","ground"].includes(p.kind)&&p.gpio===undefined));
  list(v.leds,4,"index",l=>index(l.index,4)&&point(l.at)&&color(l.color)&&["circle","square"].includes(l.shape));
  list(v.buttons,32,"name",b=>box(b)&&label(b.name));
  list(v.connectors,2,"kind",c=>box(c)&&["usb","rj45"].includes(c.kind));
  list(v.uarts,8,"port",u=>index(u.port,8)&&(u.label===undefined||label(u.label)));
  return v;
}
