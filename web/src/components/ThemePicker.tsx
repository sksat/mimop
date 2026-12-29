import { useLayoutEffect, useState } from "react";

const modes = [
  {
    value: "light",
    label: "Light",
    hint: "Light theme",
    icon: <><circle cx="8" cy="8" r="3" /><path d="M8 1.5v1.5M8 13v1.5M1.5 8H3M13 8h1.5M3.4 3.4l1 1M11.6 11.6l1 1M3.4 12.6l1-1M11.6 4.4l1-1" /></>,
  },
  {
    value: "dark",
    label: "Dark",
    hint: "Dark theme",
    icon: <path d="M13.5 9.5A5.5 5.5 0 0 1 6.5 2.5a5.5 5.5 0 1 0 7 7z" />,
  },
  {
    value: "system",
    label: "System",
    hint: "Same theme as the system",
    icon: <><rect x="2" y="3" width="12" height="8" rx="1" /><path d="M6 13.5h4" /></>,
  },
] as const;
type Mode = typeof modes[number]["value"];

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
      {modes.map(({ value, label, hint, icon }) => (
        <button
          key={value}
          type="button"
          aria-label={label}
          title={hint}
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
          <svg viewBox="0 0 16 16" aria-hidden="true">{icon}</svg>
        </button>
      ))}
    </div>
  );
}
