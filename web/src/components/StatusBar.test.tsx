import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { StatusBar } from "./StatusBar";

describe("StatusBar", () => {
  it.each(["no-firmware", "loading", "load-failed", "ready", "running", "scenario-running", "scenario-loading", "paused", "halted"] as const)("announces %s", (state) => {
    render(<StatusBar state={state} haltReason="breakpoint" />);
    const labels = { "no-firmware": "No firmware", loading: "Loading…", "load-failed": "Load failed", ready: "Ready", running: "Running", "scenario-running": "Scenario running", "scenario-loading": "Loading scenario", paused: "Paused", halted: "Halted: breakpoint" };
    expect(screen.getByRole("status", { name: "Emulator state" })).toHaveTextContent(labels[state]);
    expect(screen.queryByText(/Board:/)).not.toBeInTheDocument();
  });
});
