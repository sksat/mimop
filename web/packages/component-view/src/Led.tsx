export function Led({ name, on }: { name: string; on: boolean }) {
  return <output className="part-led" aria-label={name + " LED"} data-on={on}>{on ? "on" : "off"}</output>;
}
