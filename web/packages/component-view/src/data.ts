export { builtinBoards, uartPorts } from "./board/generatedCatalog";
// Board data for code that runs without a DOM, such as the emulator worker.
export { boards, BOARD_ART_BUTTONS, type BoardId } from "./board/catalog";
export { headerPins, type HeaderPin } from "./board/boardPins";
export { pinLabel } from "./board/pinLabel";
export { adcChannelGpio, adcChannelLabel } from "./board/analog";
export { readPinState } from "./board/pinState";
export { headerSignal } from "./board/headerSignal";
export { pendingPad } from "./board/pendingPad";
