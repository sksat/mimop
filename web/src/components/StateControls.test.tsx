import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { StateControls } from "./StateControls";

describe("StateControls", () => {
  it("explains why state controls are disabled", () => {
    render(<StateControls board="pico" loaded={false} running={false} scenarioRunning={false} saveState={vi.fn()} restoreState={vi.fn()} />);
    expect(screen.getByRole("button", { name: "Save state" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Save state" }).getAttribute("title")).toMatch(/Load firmware/i);
  });
  it("blocks loading a state while firmware is still loading", () => {
    render(<StateControls board="pico" loaded running={false} scenarioRunning={false} loadInProgress saveState={vi.fn()} restoreState={vi.fn()} />);
    expect(screen.getByRole("button", { name: "Load state" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Load state" }).getAttribute("title")).toMatch(/firmware to load/i);
  });
  it("offers a state file picker when paused", () => {
    render(<StateControls board="pico" loaded running={false} scenarioRunning={false} saveState={vi.fn()} restoreState={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: "Load state" }));
    expect(screen.getByLabelText("State file")).toHaveAttribute("accept", ".state");
  });
  it("downloads a codec-2 state with board and tick in its filename", async () => {
    const createUrl = vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:state");
    const revokeUrl = vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => {});
    const click = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (this: HTMLAnchorElement) {
      expect(this.download).toBe("pico-tick123.state");
    });
    const saveState = vi.fn().mockResolvedValue({ bytes: new Uint8Array([1]), tick: 123 });
    render(<StateControls board="pico" loaded running={false} scenarioRunning={false} saveState={saveState} restoreState={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: "Save state" }));
    await waitFor(() => expect(click).toHaveBeenCalledOnce());
    expect(saveState).toHaveBeenCalledWith(true);
    createUrl.mockRestore();
    revokeUrl.mockRestore();
    click.mockRestore();
  });
});
