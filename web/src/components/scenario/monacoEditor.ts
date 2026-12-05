import * as monaco from "monaco-editor";
import EditorWorker from "monaco-editor/editor/editor.worker.js?worker";
import TypeScriptWorker from "monaco-editor/language/typescript/ts.worker.js?worker";
import type { ScenarioEditor, EditorMarker } from "./editor";

(self as typeof self & { MonacoEnvironment: { getWorker: (moduleId: string, label: string) => Worker } }).MonacoEnvironment = {
  getWorker(_moduleId: string, label: string) {
    return label === "typescript" || label === "javascript"
      ? new TypeScriptWorker()
      : new EditorWorker();
  },
};

monaco.typescript.typescriptDefaults.setCompilerOptions({
  strict: true,
  target: monaco.typescript.ScriptTarget.ES2020,
  module: monaco.typescript.ModuleKind.ESNext,
  noEmit: true,
  moduleResolution: monaco.typescript.ModuleResolutionKind.NodeJs,
});

export function createMonacoEditor(host: HTMLElement, value: string): ScenarioEditor {
  const model = monaco.editor.createModel(value, "typescript", monaco.Uri.parse("file:///scenario.ts"));
  const editor = monaco.editor.create(host, {
    model,
    automaticLayout: true,
    minimap: { enabled: false },
    theme: "vs-dark",
  });
  let library: { dispose(): void } | undefined;
  return {
    setValue(next) {
      if (model.getValue() !== next) {
        editor.executeEdits("essiun", [{ range: model.getFullModelRange(), text: next }]);
        editor.pushUndoStop();
      }
    },
    getValue: () => model.getValue(),
    onChange(callback) {
      const subscription = model.onDidChangeContent(() => callback(model.getValue()));
      return () => subscription.dispose();
    },
    revealPosition(line, column) {
      const position = { lineNumber: line, column };
      editor.setPosition(position);
      editor.revealPositionInCenter(position);
      editor.focus();
    },
    focusAtOffset(offset) {
      editor.setPosition(model.getPositionAt(offset));
      editor.focus();
    },
    setMarkers(markers: EditorMarker[]) {
      monaco.editor.setModelMarkers(model, "scenario", markers.map((marker) => ({
        startLineNumber: marker.line,
        startColumn: marker.column,
        endLineNumber: marker.line,
        endColumn: marker.column + 1,
        message: marker.message,
        severity: monaco.MarkerSeverity.Error,
      })));
    },
    setTypes(dts) {
      library?.dispose();
      library = monaco.typescript.typescriptDefaults.addExtraLib(
        dts,
        "file:///essiun-scenario.d.ts",
      );
    },
    dispose() {
      library?.dispose();
      editor.dispose();
      model.dispose();
    },
  };
}
