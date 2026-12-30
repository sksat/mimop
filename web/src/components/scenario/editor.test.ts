import { expect, it, vi } from "vitest";
import { bindEditor, focusFromTextarea, type ScenarioEditor } from "./editor";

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

/** An editor that reports changes synchronously, as Monaco does. */
function fakeEditor(value: string) {
  let listener: ((value: string) => void) | undefined;
  const set = (next: string) => { value = next; listener?.(next); };
  return {
    type: set,
    editor: {
      getValue: () => value,
      setValue: vi.fn(set),
      onChange: (callback: (value: string) => void) => {
        listener = callback;
        return () => { listener = undefined; };
      },
    } as unknown as ScenarioEditor,
  };
}

it("keeps characters typed before the page caught up", () => {
  const { editor, type } = fakeEditor("");
  const edits: string[] = [];
  const binding = bindEditor(editor, value => edits.push(value));
  for (const text of ["a", "ab", "abc"]) type(text);
  binding.show("a");
  expect(editor.getValue()).toBe("abc");
  type("abcd");
  binding.show("abc");
  binding.show("abcd");
  expect(editor.getValue()).toBe("abcd");
  expect(edits).toEqual(["a", "ab", "abc", "abcd"]);
  expect(editor.setValue).not.toHaveBeenCalled();
});

it("reports a deletion that returns to the last shown text", () => {
  const { editor, type } = fakeEditor("x");
  const onEdit = vi.fn();
  bindEditor(editor, onEdit);
  type("xy");
  type("x");
  expect(onEdit).toHaveBeenLastCalledWith("x");
});

it("shows text from elsewhere without reporting it as an edit", () => {
  const { editor, type } = fakeEditor("draft");
  const onEdit = vi.fn();
  const binding = bindEditor(editor, onEdit);
  type("draft 2");
  onEdit.mockClear();
  binding.show("example");
  expect(editor.getValue()).toBe("example");
  expect(onEdit).not.toHaveBeenCalled();
});
