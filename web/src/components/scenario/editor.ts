export interface EditorMarker {
  line: number;
  column: number;
  message: string;
}

export interface ScenarioEditor {
  setValue(value: string): void;
  getValue(): string;
  onChange(callback: (value: string) => void): () => void;
  revealPosition(line: number, column: number): void;
  focusAtOffset(offset: number): void;
  setMarkers(markers: EditorMarker[]): void;
  setTypes(dts: string): void;
  dispose(): void;
}

export interface EditorBinding {
  /** Brings the editor to `source`, unless the editor itself sent it. */
  show(source: string): void;
  dispose(): void;
}

/**
 * Connects an editor to state that follows it with a delay. While the user
 * types faster than the page renders, `show` receives texts the editor has
 * already left behind; writing those back would delete the newer characters.
 */
export function bindEditor(editor: ScenarioEditor, onEdit: (value: string) => void): EditorBinding {
  const sent: string[] = [];
  let showing = false;
  const unsubscribe = editor.onChange(value => {
    if (showing) return;
    sent.push(value);
    onEdit(value);
  });
  return {
    show(source) {
      const echo = sent.indexOf(source);
      if (echo >= 0) {
        sent.splice(0, echo + 1);
        return;
      }
      sent.length = 0;
      if (editor.getValue() === source) return;
      showing = true;
      try { editor.setValue(source); } finally { showing = false; }
    },
    dispose: unsubscribe,
  };
}

export function focusFromTextarea(editor: ScenarioEditor, textarea: HTMLTextAreaElement | null, source: string) {
  if (textarea && document.activeElement === textarea) {
    editor.focusAtOffset(Math.min(textarea.selectionStart, source.length));
  }
}
