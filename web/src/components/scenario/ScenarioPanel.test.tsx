import { fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { expect, it, vi } from "vitest";
import { ScenarioPanel } from "./ScenarioPanel";

it("validates options and jumps to a failure site in the textarea fallback", () => {
  const runScenario = vi.fn();
  function Harness() {
    const [source, setSource] = useState("");
    return <ScenarioPanel
    board="pico"
    source={source}
    onSourceChange={setSource}
    openShared={false}
    samples={[]}
    loadSample={vi.fn()}
    loaded
    running={false}
    sysClkHz={125_000_000}
    tick={0}
    scenario={{
      status: "done",
      result: {
        type: "scenario_done", epoch: 2, passed: false, tick: 100,
        outcome: { failure: { kind: "WaitTimeout", message: "timed out", site: { file: "scenario.ts", line: 2, column: 3 } } },
        text: "scenario failed", log: [],
      },
      diagnostics: [], types: null, error: null,
    }}
    runScenario={runScenario}
    stopScenario={vi.fn()}
    compileScenario={vi.fn()}
    requestScenarioTypes={vi.fn()}
    />;
  }
  render(<Harness />);
  fireEvent.click(screen.getByRole("button", { name: /Scenarios/ }));
  const textarea = screen.getByRole("textbox", { name: "Scenario source" }) as HTMLTextAreaElement;
  fireEvent.change(textarea, { target: { value: "first\n  second" } });
  fireEvent.click(screen.getByRole("button", { name: "Run scenario" }));
  fireEvent.click(screen.getByRole("button", { name: "scenario.ts:2:3" }));
  expect(textarea.selectionStart).toBe(8);
  fireEvent.change(textarea, { target: { value: "changed" } });
  expect(screen.queryByRole("heading", { name: "Diagnostics" })).not.toBeInTheDocument();
  fireEvent.change(screen.getByLabelText("Seed"), { target: { value: "-1" } });
  expect(screen.getByRole("button", { name: "Run scenario" })).toBeDisabled();
  fireEvent.change(screen.getByLabelText("Seed"), { target: { value: "7" } });
  fireEvent.change(screen.getByLabelText("Limit"), { target: { value: "1ms" } });
  fireEvent.click(screen.getByRole("button", { name: "Run scenario" }));
  expect(runScenario).toHaveBeenCalledWith("changed", { seed: "7", limitTicks: 125_000 });
});
