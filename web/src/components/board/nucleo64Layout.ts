/** 5.6 units per millimetre around the 70 x 82.5 mm board, with the outer pin names beside it. */
export const NUCLEO64_VIEW = "-36 0 472 482";
export const NUCLEO64_PLACE = { x: 4, y: 14, scale: 5.6 };

/** First pins in millimetres. The drawing and the pin names share these. */
export const NUCLEO64_HEADERS = {
  CN7: { x: 3.25, y: 31.7, cols: 2, rows: 19 }, CN10: { x: 64.21, y: 31.7, cols: 2, rows: 19 },
  CN6: { x: 10.87, y: 41.9, cols: 1, rows: 8 }, CN8: { x: 10.87, y: 64.76, cols: 1, rows: 6 },
  CN5: { x: 59.13, y: 32.8, cols: 1, rows: 10 }, CN9: { x: 59.13, y: 59.68, cols: 1, rows: 8 },
} as const;
