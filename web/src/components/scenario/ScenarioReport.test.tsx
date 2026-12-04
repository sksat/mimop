import { render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { ScenarioReport } from "./ScenarioReport";

it("keeps progress ticks and report text outside the live status", () => {
  const scenario = { status: "running", result: null, diagnostics: [], error: null };
  const { rerender } = render(<ScenarioReport scenario={scenario} tick={125_000} sysClkHz={125_000_000} outcome={undefined} onJump={vi.fn()} />);
  expect(screen.getByRole("status")).toHaveTextContent("Running");
  expect(screen.getByRole("status")).not.toHaveTextContent("ms");
  rerender(<ScenarioReport scenario={scenario} tick={250_000} sysClkHz={125_000_000} outcome={undefined} onJump={vi.fn()} />);
  expect(screen.getByRole("status")).toHaveTextContent("Running");
  expect(screen.getByText("at 2.00 ms")).toBeInTheDocument();
});
