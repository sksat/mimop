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
  setMarkers(markers: EditorMarker[]): void;
  setTypes(dts: string): void;
  dispose(): void;
}
