import { useLayoutEffect, useState } from "react";

const modes = ["light", "dark", "system"] as const;
type Mode = typeof modes[number];

function preference(): Mode {
  try {
    const saved = localStorage.getItem("mimop-theme");
    if (saved === "light" || saved === "dark") return saved;
  } catch {
    // Storage may be disabled in an embedded browser.
  }
  return "system";
}

export function ThemePicker() {
  const [mode, setMode] = useState(preference);

  useLayoutEffect(() => {
    const media = window.matchMedia?.("(prefers-color-scheme: dark)");
    const apply = () => {
      document.documentElement.dataset.theme =
        mode === "system" ? (media?.matches ? "dark" : "light") : mode;
    };
    apply();
    if (mode !== "system") return;
    media?.addEventListener("change", apply);
    return () => media?.removeEventListener("change", apply);
  }, [mode]);

  return (
    <div className="theme-picker" role="group" aria-label="Theme">
      {modes.map(value => (
        <button
          key={value}
          type="button"
          aria-pressed={mode === value}
          onClick={() => {
            setMode(value);
            try {
              localStorage.setItem("mimop-theme", value);
            } catch {
              // Keep the choice for this tab.
            }
          }}
        >
          {value[0].toUpperCase() + value.slice(1)}
        </button>
      ))}
    </div>
  );
}
