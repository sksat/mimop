import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ShareButton } from "./ShareButton";
import { StateControls } from "./StateControls";
import { useSavedState } from "../hooks/useSavedState";
import type { Board } from "../wasm";
import type { ComponentProps } from "react";

function TestControls({ board, saveState, restoreState, ...props }: Omit<ComponentProps<typeof StateControls>, "state"> & {
  board: Board;
  saveState: (compressed: boolean) => Promise<{ bytes: Uint8Array; tick: number }>;
  restoreState: (data: Uint8Array) => Promise<unknown>;
}) {
  const state = useSavedState(board, saveState, restoreState);
  return <>
    <ShareButton share={vi.fn()} shareWithoutFirmware={vi.fn()} shareWithoutScenario={vi.fn()}
      hasScenario={false} includeScenario={false} setIncludeScenario={vi.fn()} dismiss={vi.fn()}
      status={{ kind: "idle" }} stateEnabled={props.loaded} downloadState={state.save} />
    <StateControls {...props} state={state} />
  </>;
}

describe("StateControls", () => {
  it("explains why state controls are disabled", () => {
    const saveState = vi.fn();
    render(<TestControls board="pico" loaded={false} running={false} scenarioRunning={false} saveState={saveState} restoreState={vi.fn()} />);
    expect(screen.getByRole("button", { name: "Save snapshot" })).toHaveAttribute("aria-disabled", "true");
    expect(screen.getByRole("button", { name: "Save snapshot" }).getAttribute("title")).toMatch(/Load firmware/i);
    fireEvent.click(screen.getByRole("button", { name: "Save snapshot" }));
    expect(saveState).not.toHaveBeenCalled();
  });
  it("blocks loading a state while firmware is still loading", () => {
    render(<TestControls board="pico" loaded running={false} scenarioRunning={false} loadInProgress saveState={vi.fn()} restoreState={vi.fn()} />);
    expect(screen.getByRole("button", { name: "Load state" })).toHaveAttribute("aria-disabled", "true");
    expect(screen.getByRole("button", { name: "Load state" }).getAttribute("title")).toMatch(/firmware to load/i);
    const picker = screen.getByLabelText("State file");
    const openPicker = vi.spyOn(picker, "click");
    fireEvent.click(screen.getByRole("button", { name: "Load state" }));
    expect(openPicker).not.toHaveBeenCalled();
  });
  it("offers a state file picker when paused", () => {
    render(<TestControls board="pico" loaded running={false} scenarioRunning={false} saveState={vi.fn()} restoreState={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: "Load state" }));
    expect(screen.getByLabelText("State file")).toHaveAttribute("accept", ".state");
  });
  it("downloads a codec-2 state with board and tick in its filename", async () => {
    const createUrl = vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:state");
    const revokeUrl = vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => {});
    const timeout = vi.spyOn(globalThis, "setTimeout");
    const click = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (this: HTMLAnchorElement) {
      expect(this.download).toBe("pico-tick123.state");
    });
    const saveState = vi.fn().mockResolvedValue({ bytes: new Uint8Array([1]), tick: 123 });
    render(<TestControls board="pico" loaded running={false} scenarioRunning={false} saveState={saveState} restoreState={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: "Save snapshot" }));
    await waitFor(() => expect(click).toHaveBeenCalledOnce());
    expect(saveState).toHaveBeenCalledWith(true);
    expect(timeout).toHaveBeenCalledWith(expect.any(Function), 30_000);
    createUrl.mockRestore();
    revokeUrl.mockRestore();
    timeout.mockRestore();
    click.mockRestore();
  });
});
