export type Board = BuiltinBoard | (string & { readonly __registeredBoard: unique symbol });

export type BuiltinBoard = Exclude<import("@sksat/mimop-component-view/data").BoardId,"pico-w">;
