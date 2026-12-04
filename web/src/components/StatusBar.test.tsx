import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { StatusBar } from "./StatusBar";

describe("StatusBar", () => {
  it.each(["no-firmware", "loading", "load-failed", "ready", "running", "paused", "halted"] as const)("announces %s", (state) => {
    render(<StatusBar board="Raspberry Pi Pico" state={state} haltReason="breakpoint" />);
    const labels = { "no-firmware": "No firmware", loading: "Loading…", "load-failed": "Load failed", ready: "Ready", running: "Running", paused: "Paused", halted: "Halted: breakpoint" };
    expect(screen.getByRole("status")).toHaveTextContent(labels[state]);
    expect(screen.getByText("Board: Raspberry Pi Pico")).toBeVisible();
  });
});
