import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ShareButton } from "./ShareButton";
import { useSavedState } from "../hooks/useSavedState";

function TestControls({ loaded, saveState }: { loaded: boolean; saveState: Parameters<typeof useSavedState>[1] }) {
  const state = useSavedState("pico", saveState, vi.fn());
  return <ShareButton share={vi.fn()} shareWithoutFirmware={vi.fn()} shareWithoutScenario={vi.fn()}
      hasScenario={false} includeScenario={false} setIncludeScenario={vi.fn()} dismiss={vi.fn()}
      status={{ kind: "idle" }} stateEnabled={loaded} downloadState={state.save} />;
}

describe("Save snapshot", () => {
  it("explains why saving is disabled", () => {
    const saveState = vi.fn();
    render(<TestControls loaded={false} saveState={saveState} />);
    expect(screen.getByRole("button", { name: "Save snapshot" })).toHaveAttribute("aria-disabled", "true");
    expect(screen.getByRole("button", { name: "Save snapshot" }).getAttribute("title")).toMatch(/Load firmware/i);
    fireEvent.click(screen.getByRole("button", { name: "Save snapshot" }));
    expect(saveState).not.toHaveBeenCalled();
  });
  it("downloads a codec-2 state with board and tick in its filename", async () => {
    const createUrl = vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:state");
    const revokeUrl = vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => {});
    const timeout = vi.spyOn(globalThis, "setTimeout");
    const click = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (this: HTMLAnchorElement) {
      expect(this.download).toBe("pico-tick123.state");
    });
    const saveState = vi.fn().mockResolvedValue({ bytes: new Uint8Array([1]), tick: 123 });
    render(<TestControls loaded saveState={saveState} />);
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
