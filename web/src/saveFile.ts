interface FileHandle { createWritable(): Promise<{ write(data: Blob): Promise<void>; close(): Promise<void> }> }
type SavePicker = (options: {
  suggestedName: string;
  types?: Array<{ description: string; accept: Record<string, string[]> }>;
}) => Promise<FileHandle>;

function fileName(text: string) {
  // Windows refuses these characters, and a leading dot hides the file.
  return text.replace(/[\\/:*?"<>|\p{Cc}]/gu, "-").replace(/^[.\s]+/, "").trim();
}

/** For browsers that only download. They would take the suggested name without asking. */
function askName(suggested: string) {
  return new Promise<string | null>(resolve => {
    const dialog = document.createElement("dialog");
    dialog.className = "save-as";
    dialog.setAttribute("aria-label", "Save as");
    const form = document.createElement("form");
    const label = document.createElement("label");
    const input = document.createElement("input");
    input.value = suggested;
    input.required = true;
    label.append("File name ", input);
    const save = document.createElement("button");
    save.textContent = "Save";
    const cancel = document.createElement("button");
    cancel.type = "button";
    cancel.textContent = "Cancel";
    form.append(label, save, cancel);
    dialog.append(form);
    let chosen: string | null = null;
    form.onsubmit = event => {
      event.preventDefault();
      const name = fileName(input.value);
      if (!name) return input.select();
      // Keep the type of the file when only its name was typed.
      const extension = suggested.slice(suggested.lastIndexOf("."));
      chosen = /\.[a-z]\w*$/i.test(name) ? name : name + extension;
      dialog.close();
    };
    cancel.onclick = () => dialog.close();
    // Panels close on a click outside of them, and this one belongs to them.
    for (const type of ["pointerdown", "click", "keydown"]) dialog.addEventListener(type, event => event.stopPropagation());
    dialog.onclose = () => { dialog.remove(); resolve(chosen); };
    // A modal dialog closes the popover it was opened from, unless it is inside.
    (document.activeElement?.closest("[popover]") ?? document.body).append(dialog);
    dialog.showModal();
    input.setSelectionRange(0, suggested.lastIndexOf("."));
  });
}

/**
 * Ask where to save a file, and save it. False when the user cancels.
 * Browsers open their dialog only within a few seconds after a click.
 */
export async function saveFile(suggestedName: string, description: string, data: Blob): Promise<boolean> {
  const suggested = fileName(suggestedName);
  const picker = (window as { showSaveFilePicker?: SavePicker }).showSaveFilePicker;
  if (picker) {
    let handle: FileHandle | undefined;
    try {
      handle = await picker.call(window, {
        suggestedName: suggested,
        types: [{ description, accept: { [data.type || "application/octet-stream"]: [suggested.slice(suggested.lastIndexOf("."))] } }],
      });
    } catch (error) {
      if (error instanceof DOMException && error.name === "AbortError") return false;
      // An embedded page or an expired click may not open the dialog.
    }
    if (handle) {
      const file = await handle.createWritable();
      await file.write(data);
      await file.close();
      return true;
    }
  }
  const name = await askName(suggested);
  if (name === null) return false;
  const url = URL.createObjectURL(data);
  const link = document.createElement("a");
  link.href = url;
  link.download = name;
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 30_000);
  return true;
}
