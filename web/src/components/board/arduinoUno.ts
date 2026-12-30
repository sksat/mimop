// Millimetres on the board turned so that USB is at the top: x from the edge with the power and
// analog headers, y from the USB edge. Outline and holes follow section 5.4 of the A000066
// datasheet, the parts its board topology (section 3.1).

export const UNO_WIDTH = 53.34;
export const UNO_HEIGHT = 68.58;
/** The USB connector reaches over the edge. */
export const UNO_OVERHANG = 6.4;

export const UNO_PITCH = 2.54;
export const headerRow = (first: number, count: number) => Array.from({ length: count }, (_, i) => first + i * UNO_PITCH);
/** Heights of the header pins: NC to VIN, then A0 to A5. */
export const LEFT_ROWS = [...headerRow(27.94, 8), ...headerRow(50.8, 6)];
/** Heights of the header pins: SCL to D8, then D7 to D0. */
export const RIGHT_ROWS = [...headerRow(18.796, 10), ...headerRow(45.72, 8)];
