import { useEffect, useMemo, useRef, useState } from "react";
import type { Board } from "../../wasm";
import type { Sample } from "../../samples";
import type { WorkerEvent } from "../../worker/protocol";
import { examplesForBoard, type ScenarioExample } from "../../scenario/examples";
import { parseLimit, parseSeed } from "../../scenario/options";
import type { ScenarioEditor, EditorMarker } from "./editor";

interface Props {
  board: Board;
  source: string;
  onSourceChange: (source: string) => void;
  openShared: boolean;
  samples: Sample[];
  loadedSampleId?: string;
  loadSample: (sample: Sample) => Promise<boolean>;
  loaded: boolean;
  running: boolean;
  sysClkHz: number;
  tick: number;
  scenario: {
    status: string;
    result: Extract<WorkerEvent, { type: "scenario_done" }> | null;
    diagnostics: unknown[];
    types: string | null;
    error: string | null;
  };
  runScenario: (source: string, options: { seed: string; limitTicks?: number }) => void;
  stopScenario: () => void;
  compileScenario: (source: string) => void;
  requestScenarioTypes: () => void;
}

interface Site {
  file: string;
  line: number;
  column: number;
}

interface Failure {
  kind?: string;
  message?: string;
  site?: Site | null;
  pending?: Array<{ description: string; deadline?: number | null; site?: Site | null }>;
  uart_tail?: string[][];
  recent_gpio?: Array<{ tick: number; pin: number; level: boolean }>;
}

function diagnosticsOf(values: unknown[]): EditorMarker[] {
  return values.flatMap((value) => {
    if (!value || typeof value !== "object") return [];
    const diagnostic = value as Partial<EditorMarker>;
    if (typeof diagnostic.line !== "number" || typeof diagnostic.column !== "number") return [];
    return [{
      line: diagnostic.line,
      column: diagnostic.column,
      message: String(diagnostic.message ?? "Compile error"),
    }];
  });
}

export function ScenarioPanel(props: Props) {
  const [open, setOpen] = useState(false);
  const { source, onSourceChange: setSource } = props;
  const [edited, setEdited] = useState(() => source !== "");
  const [selected, setSelected] = useState<ScenarioExample | null>(null);
  const [seed, setSeed] = useState("0");
  const [limit, setLimit] = useState("");
  const [editorReady, setEditorReady] = useState(false);
  const hostRef = useRef<HTMLDivElement>(null);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const editorRef = useRef<ScenarioEditor | null>(null);
  const sourceRef = useRef(source);
  const { compileScenario, requestScenarioTypes } = props;
  const [available, setAvailable] = useState<ScenarioExample[]>([]);
  const outcome = props.scenario.result?.outcome as {
    failure?: Failure | null;
    warnings?: string[];
    log?: Array<[number, string]>;
  } | undefined;
  const failure = outcome?.failure;
  const seedValue = parseSeed(seed);
  const limitTicks = parseLimit(limit, props.sysClkHz);
  const busy = props.scenario.status === "running" || props.scenario.status === "loading-module";
  const markers = useMemo(() => {
    const items = diagnosticsOf(props.scenario.diagnostics);
    if (failure?.site) {
      items.push({
        line: failure.site.line,
        column: failure.site.column,
        message: failure.message ?? failure.kind ?? "Scenario failed",
      });
    }
    return items;
  }, [props.scenario.diagnostics, failure]);

  useEffect(() => {
    sourceRef.current = source;
    editorRef.current?.setValue(source);
  }, [source]);

  useEffect(() => {
    if (props.openShared) {
      setOpen(true);
      setEdited(true);
    }
  }, [props.openShared]);

  useEffect(() => {
    if (!open) return;
    requestScenarioTypes();
  }, [open, requestScenarioTypes]);

  useEffect(() => {
    if (!open) return;
    let active = true;
    void examplesForBoard(props.board).then((items) => {
      if (active) setAvailable(items);
    });
    return () => { active = false; };
  }, [open, props.board]);

  useEffect(() => {
    if (!open || !hostRef.current || import.meta.env.MODE === "test") return;
    let cancelled = false;
    let unsubscribe: (() => void) | undefined;
    void import("./monacoEditor").then(({ createMonacoEditor }) => {
      if (cancelled || !hostRef.current) return;
      const editor = createMonacoEditor(hostRef.current, sourceRef.current);
      editorRef.current = editor;
      unsubscribe = editor.onChange((value) => {
        if (value !== sourceRef.current) {
          setEdited(true);
          setSource(value);
        }
      });
      if (props.scenario.types) editor.setTypes(props.scenario.types);
      editor.setMarkers(markers);
      setEditorReady(true);
    });
    return () => {
      cancelled = true;
      unsubscribe?.();
      editorRef.current?.dispose();
      editorRef.current = null;
      setEditorReady(false);
    };
    // Monaco is created once for each opening.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  useEffect(() => {
    if (props.scenario.types) editorRef.current?.setTypes(props.scenario.types);
  }, [props.scenario.types]);

  useEffect(() => {
    editorRef.current?.setMarkers(markers);
  }, [markers]);

  useEffect(() => {
    if (!open) return;
    const timer = setTimeout(() => compileScenario(source), 300);
    return () => clearTimeout(timer);
  }, [open, source, compileScenario]);

  function jump(site: Site) {
    if (editorRef.current) {
      editorRef.current.revealPosition(site.line, site.column);
      return;
    }
    const textarea = textareaRef.current;
    if (!textarea) return;
    const lines = source.split("\n");
    const offset = lines.slice(0, site.line - 1).reduce((sum, line) => sum + line.length + 1, 0);
    textarea.focus();
    textarea.setSelectionRange(offset + site.column - 1, offset + site.column - 1);
  }

  function siteButton(site: Site, key: string) {
    return <button key={key} type="button" className="scenario-site" onClick={() => jump(site)}>
      scenario.ts:{site.line}:{site.column}
    </button>;
  }

  async function choose(id: string) {
    const example = available.find((item) => item.id === id);
    if (!example) return;
    if (edited && source !== await example.load() && !window.confirm("Replace the edited scenario draft?")) return;
    setSource(await example.load());
    setEdited(false);
    setSelected(example);
  }

  const pairedSample = props.samples.find((sample) => sample.id === selected?.sampleId);
  const runDisabled = !props.loaded || props.running || busy || seedValue === null || limitTicks === null;

  return <section className="scenario-panel" aria-label="Scenarios">
    <button type="button" className="scenario-toggle" aria-expanded={open} onClick={() => setOpen((value) => !value)}>
      Scenarios <span aria-hidden="true">{open ? "▾" : "▸"}</span>
    </button>
    {open && <div className="scenario-body">
      <div className="scenario-row">
        <label htmlFor="scenario-example">Example</label>
        <select id="scenario-example" value={selected?.id ?? ""} onChange={(event) => void choose(event.target.value)}>
          <option value="">Choose an example</option>
          {available.map((example) => <option key={example.id} value={example.id}>{example.title}</option>)}
        </select>
        {pairedSample && props.loadedSampleId !== pairedSample.id && <button type="button" className="btn" disabled={busy || props.running} onClick={() => void props.loadSample(pairedSample)}>Load firmware sample</button>}
      </div>
      <p className="scenario-guidance">Type diagnostics guide editing; execution strips types.</p>
      <div ref={hostRef} className="scenario-monaco" aria-hidden={!editorReady} />
      {!editorReady && <textarea ref={textareaRef} aria-label="Scenario source" className="scenario-textarea" spellCheck={false} value={source} onChange={(event) => { setEdited(true); setSource(event.target.value); }} />}
      <div className="scenario-row">
        <label htmlFor="scenario-seed">Seed</label>
        <input id="scenario-seed" inputMode="numeric" value={seed} onChange={(event) => setSeed(event.target.value)} aria-invalid={seedValue === null} />
        <label htmlFor="scenario-limit">Limit</label>
        <input id="scenario-limit" placeholder="10s default" value={limit} onChange={(event) => setLimit(event.target.value)} aria-invalid={limitTicks === null} />
      </div>
      {seedValue === null && <p role="alert">Seed must be a decimal u64.</p>}
      {limitTicks === null && <p role="alert">Limit must be a nonnegative time in ms or s.</p>}
      <div className="scenario-row">
        {busy ? <button type="button" className="btn" onClick={props.stopScenario}>Stop scenario</button> : <button type="button" className="btn" disabled={runDisabled} onClick={() => props.runScenario(source, { seed: seedValue!, limitTicks: limitTicks ?? undefined })}>Run scenario</button>}
        <span>Runs from reset; the board stays at the end state.</span>
      </div>
      <div className="scenario-result" aria-live="polite">
        <strong>{props.scenario.status === "running" ? `Running at ${(props.tick / props.sysClkHz * 1000).toFixed(2)} ms` : props.scenario.status === "done" ? props.scenario.result?.passed ? "Passed" : `Failed: ${failure?.kind ?? "unknown"}` : props.scenario.status === "compile-error" ? "Compile error" : props.scenario.status === "loading-module" ? "Loading scenario module" : props.scenario.status === "stopped" ? "Stopped" : props.scenario.status === "error" ? "Error" : "Idle"}</strong>
        {props.scenario.error && <p role="alert">{props.scenario.error}</p>}
        {props.scenario.result && <pre className="scenario-report">{props.scenario.result.text}</pre>}
        {outcome?.log?.length ? <div><h3>Log</h3>{outcome.log.map(([tick, message], index) => <p key={index}>{(tick / props.sysClkHz * 1000).toFixed(2)} ms: {message}</p>)}</div> : null}
        {outcome?.warnings?.length ? <div><h3>Warnings</h3>{outcome.warnings.map((warning, index) => <p key={index}>{warning}</p>)}</div> : null}
        {failure?.site && siteButton(failure.site, "failure")}
        {failure?.pending?.length ? <div><h3>Pending waits</h3>{failure.pending.map((wait, index) => <p key={index}>{wait.description} (deadline: {wait.deadline ?? "none"}) {wait.site && siteButton(wait.site, `wait-${index}`)}</p>)}</div> : null}
        {failure?.uart_tail?.length ? <div><h3>UART tail</h3><pre>{JSON.stringify(failure.uart_tail, null, 2)}</pre></div> : null}
        {failure?.recent_gpio?.length ? <div><h3>Recent GPIO edges</h3>{failure.recent_gpio.map((edge, index) => <p key={index}>tick {edge.tick}: GPIO{edge.pin} {edge.level ? "rise" : "fall"}</p>)}</div> : null}
        {markers.length > 0 && <div><h3>Diagnostics</h3>{diagnosticsOf(props.scenario.diagnostics).map((marker, index) => <p key={index}>{siteButton({ file: "scenario.ts", line: marker.line, column: marker.column }, `diag-${index}`)} {marker.message}</p>)}</div>}
      </div>
    </div>}
  </section>;
}
