import { expect, it, vi } from "vitest";
import { focusFromTextarea, type ScenarioEditor } from "./editor";

it("moves focused fallback caret into the editor", () => {
  const textarea = document.createElement("textarea");
  document.body.append(textarea);
  textarea.value = "one\ntwo";
  textarea.focus();
  textarea.setSelectionRange(5, 5);
  const focusAtOffset = vi.fn();
  focusFromTextarea({ focusAtOffset } as unknown as ScenarioEditor, textarea, textarea.value);
  expect(focusAtOffset).toHaveBeenCalledWith(5);
  textarea.remove();
});
