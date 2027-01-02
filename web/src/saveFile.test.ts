import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { saveFile } from "./saveFile";

const data = new Blob(["hello"], { type: "application/toml" });
const downloaded: string[] = [];

beforeEach(() => {
  downloaded.length = 0;
  HTMLDialogElement.prototype.showModal = function () { this.open = true; };
  HTMLDialogElement.prototype.close = function () { this.open = false; this.dispatchEvent(new Event("close")); };
  URL.createObjectURL = vi.fn(() => "blob:file");
  URL.revokeObjectURL = vi.fn();
  vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (this: HTMLAnchorElement) { downloaded.push(this.download); });
});
afterEach(() => {
  Reflect.deleteProperty(window, "showSaveFilePicker");
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

function picker(implementation: () => Promise<unknown>) {
  const show = vi.fn(implementation);
  Object.assign(window, { showSaveFilePicker: show });
  return show;
}

function answer(name?: string) {
  const dialog = document.querySelector("dialog")!;
  if (name === undefined) return dialog.querySelector<HTMLButtonElement>("button[type=button]")!.click();
  dialog.querySelector("input")!.value = name;
  dialog.querySelector("form")!.requestSubmit();
}

it("writes to the file chosen in the dialog of the browser", async () => {
  const file = { write: vi.fn(), close: vi.fn() };
  const show = picker(async () => ({ createWritable: async () => file }));
  expect(await saveFile("pico-inputs.toml", "Recorded inputs", data)).toBe(true);
  expect(show).toHaveBeenCalledWith({
    suggestedName: "pico-inputs.toml",
    types: [{ description: "Recorded inputs", accept: { "application/toml": [".toml"] } }],
  });
  expect(file.write).toHaveBeenCalledExactlyOnceWith(data);
  expect(file.close).toHaveBeenCalledOnce();
  expect(downloaded).toEqual([]);
});

it("saves nothing when that dialog is cancelled", async () => {
  picker(async () => { throw new DOMException("cancelled", "AbortError"); });
  expect(await saveFile("a.toml", "Inputs", data)).toBe(false);
  expect(document.querySelector("dialog")).toBeNull();
});

it("reports a file that cannot be written", async () => {
  picker(async () => ({ createWritable: async () => { throw Error("disk full"); } }));
  await expect(saveFile("a.toml", "Inputs", data)).rejects.toThrow("disk full");
  expect(downloaded).toEqual([]);
});

it.each([
  ["my inputs", "my inputs.toml"],
  ["v1.2", "v1.2.toml"],
  ["notes.txt", "notes.txt"],
  ["a/b:c.toml", "a-b-c.toml"],
])("asks for a name where the browser only downloads: %s", async (typed, name) => {
  const saved = saveFile("a.toml", "Inputs", data);
  expect(document.querySelector("dialog input")).toHaveValue("a.toml");
  answer(typed);
  expect(await saved).toBe(true);
  expect(downloaded).toEqual([name]);
  expect(document.querySelector("dialog")).toBeNull();
});

it("keeps asking until the name is usable, and can be cancelled", async () => {
  const saved = saveFile("a.toml", "Inputs", data);
  answer(" .. ");
  expect(document.querySelector("dialog")).not.toBeNull();
  answer();
  expect(await saved).toBe(false);
  expect(downloaded).toEqual([]);
});

it("asks for a name when the browser refuses its own dialog", async () => {
  picker(async () => { throw new DOMException("no user activation", "SecurityError"); });
  const saved = saveFile("a.toml", "Inputs", data);
  await vi.waitFor(() => expect(document.querySelector("dialog")).not.toBeNull());
  answer("b.toml");
  expect(await saved).toBe(true);
  expect(downloaded).toEqual(["b.toml"]);
});
