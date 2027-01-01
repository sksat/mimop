import type { ComponentId } from "../connected/components";

const pins = (count: number, y: number) => Array.from({ length: count }, (_, i) =>
  <rect key={`${y}-${i}`} x={24 - count * 3 + i * 6 + 1.5} y={y} width="3" height="5" fill="#b9bdc4" />);

/** Small pictures of the components, with the same colours as on the board surface. */
export function ComponentIcon({ id }: { id?: ComponentId }) {
  return <svg className="component-icon" viewBox="0 0 48 36" aria-hidden="true">
    {id === "ws2812" && ["#e85a5a", "#48c58a", "#448ade"].map((fill, i) => <circle key={fill} cx={10 + 14 * i} cy="18" r="6" fill={fill} />)}
    {id === "led" && <><path d="M20 19v15m8-15v12" stroke="#98a5af" strokeWidth="2" /><path d="M15 21v-9a9 9 0 0 1 18 0v9h2v3H13v-3z" fill="#279e66" /><path d="M19 14v-2a5 5 0 0 1 5-5" fill="none" stroke="#baf7ca" strokeWidth="2" /></>}
    {id === "button" && <><rect x="12" y="6" width="24" height="24" rx="3" fill="#3a4048" /><circle cx="24" cy="18" r="8" fill="#ad3853" /></>}
    {id === "joystick" && <><path d="M19 3h10v10h10v10H29v10H19V23H9V13h10z" fill="#283948" /><circle cx="24" cy="18" r="5" fill="#ad3853" /></>}
    {id === "st7789" && <><rect x="8" y="1" width="32" height="34" rx="2" fill="#1c4f86" /><rect x="11" y="4" width="26" height="24" fill="#0b1626" />
      <path d="M14 22l6-8 5 5 4-6 5 9z" fill="#ffd339" /></>}
    {(id === "w25q16" || id === "eeprom" || !id || ["sram", "nor", "nand", "sdram"].includes(id)) && <>{pins(4, 4)}{pins(4, 27)}<rect x="9" y="8" width="30" height="20" rx="2" fill="#24262b" />
      <circle cx="13" cy="24" r="1.5" fill="#8a8f98" /></>}
  </svg>;
}
