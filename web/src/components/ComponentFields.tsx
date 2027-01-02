import type { Draft } from "../connected/components";

interface Props {
  draft: Draft;
  values: Record<string, string>;
  disabled: boolean;
  /** Fields that something else decides. */
  fixed?: string[];
  set: (id: string, value: string) => void;
}

/** The options of a component and the pins that its signals connect to. */
export function ComponentFields({ draft, values, disabled, fixed = [], set }: Props) {
  return <>
    {draft.kind.options.map(({ id, label, choices, fallback }) => <label key={id}>{fallback ? `${label} (default ${fallback})` : label}
      {choices ? <select value={values[id]} disabled={disabled || fixed.includes(id)} onChange={event => set(id, event.target.value)}>
        {choices.map(({ value, label }) => <option key={value} value={value}>{label}</option>)}
      </select> : <input value={values[id]} maxLength={16} disabled={disabled || fixed.includes(id)} onChange={event => set(id, event.target.value)} />}
    </label>)}
    {draft.kind.signals.map(signal => <label key={signal}>{signal === "pin" ? "Pin" : signal.toUpperCase()}
      <select value={values[signal]} disabled={disabled} onChange={event => set(signal, event.target.value)}>
        {draft.optional?.includes(signal) ? <option value="">Not connected</option> : <option value="" disabled>Choose a pin</option>}
        {draft.pins[signal].map(({ name, label, usedBy }) =>
          <option key={name} value={name} disabled={!!usedBy}>{usedBy ? `${label}: ${usedBy}` : label}</option>)}
      </select>
    </label>)}
  </>;
}
