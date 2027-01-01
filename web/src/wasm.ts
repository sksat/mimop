export type Board = BuiltinBoard | (string & { readonly __registeredBoard: unique symbol });

export type BuiltinBoard =
  | "pico"
  | "pico2"
  | "xiao-rp2040"
  | "xiao-rp2350"
  | "xiao-ch32x035"
  | "nrf52840-dk"
  | "xiao-nrf52840"
  | "arduino-uno"
  | "nucleo-f411re"
  | "nucleo-l476rg"
  | "nucleo-f446re"
  | "nucleo-g071rb"
  | "nucleo-h743zi2"
  | "nucleo-h753zi"
  | "blue-pill";
