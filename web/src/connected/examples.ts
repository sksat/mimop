import { nativeBoard } from "../nativeBoard";
import type { Board } from "../wasm";

export function componentExamples(board: Board): string[] {
  switch (nativeBoard(board)?.inventory.profile ?? board) {
    case "arduino-nano":
    case "arduino-uno":
      return ["24c02@0x50,scl=PC5,sda=PC4", "i2c-regs@0x08,scl=PC5,sda=PC4"];
    case "pico":
    case "pico2":
    case "xiao-rp2040":
    case "xiao-rp2350":
      return [
        "st7789,sck=GP18,mosi=GP19,dc=GP16,cs=GP17,rst=GP20,bl=GP21",
        "ws2812,pin=GP16,order=grb",
        "w25q16,sck=GP2,mosi=GP3,miso=GP4,cs=GP5",
        "24c02@0x50,scl=GP7,sda=GP6",
        "joystick,up=GP3,down=GP4,left=GP2,right=GP5,press=GP6,name=A",
        "button,pin=GP7,name=B",
        "led,pin=GP2,name=D",
      ];
    case "nucleo-f411re":
    case "nucleo-l476rg":
    case "nucleo-f446re":
    case "nucleo-g071rb":
      return ["w25q16,sck=PA5,mosi=PA7,miso=PA6,cs=PB6", "24c02@0x50,scl=PB8,sda=PB9"];
    case "nucleo-h743zi2":
    case "nucleo-h753zi":
      return ["w25q16,sck=PA5,mosi=PB5,miso=PA6,cs=PB6,spi=1", "24c02@0x50,scl=PB8,sda=PB9,i2c=1"];
    case "blue-pill":
      return ["w25q16,sck=PA5,mosi=PA7,miso=PA6,cs=PA4", "24c02@0x50,scl=PB6,sda=PB7"];
    case "xiao-ch32x035":
      return ["w25q16,sck=D8,mosi=D10,miso=D9,cs=D3", "24c02@0x50,scl=D5,sda=D4", "ws2812,pin=D0,order=grb"];
    default:
      return [];
  }
}
