import { useEffect, useMemo, useRef, useState } from "react";
import type { Board } from "../../wasm";
import type { Sample } from "../../samples";
import type { EventPayload } from "../../session/protocol";
import { examplesForBoard, type ScenarioExample } from "../../scenario/examples";
import { parseLimit, parseSeed } from "../../scenario/options";
import { bindEditor, focusFromTextarea, type EditorBinding, type ScenarioEditor } from "./editor";
import { diagnosticsOf, type Site, type Failure } from "../../scenario/status";
import { ScenarioReport } from "./ScenarioReport";

interface Props {
  projectSeed?: string;
  onSeed?: (seed:string)=>void;
  firmwareReason?: string;
  board: Board;
  source: string;
  onSourceChange: (source: string) => void;
  active: boolean;
  openShared: boolean;
  openRequest?: number;
  samples: Sample[];
  loadedSampleId?: string;
  loadSample: (sample: Sample) => Promise<boolean>;
  loaded: boolean;
  running: boolean;
  sysClkHz: number;
  tick: number;
  scenario: {
    status: string;
    result: Extract<EventPayload, { type: "scenario_done" }> | null;
    diagnostics: unknown[];
    types: string | null;
    error: string | null;
  };
  runScenario: (source: string, options: { seed: string; limitTicks?: number }) => void;
  compileScenario: (source: string) => void;
  requestScenarioTypes: () => void;
}

export function ScenarioPanel(props: Props) {
  const open = props.active;
  const { source, onSourceChange: setSource } = props;
  const [edited, setEdited] = useState(() => source !== "");
  const [selected, setSelected] = useState<ScenarioExample | null>(null);
  const [localSeed, setLocalSeed] = useState("0");
  const seed = props.projectSeed ?? localSeed;
  const setSeed = props.onSeed ?? setLocalSeed;
  const [limit, setLimit] = useState("");
  const [editorReady, setEditorReady] = useState(false);
  const [editorFailed, setEditorFailed] = useState(false);
  const hostRef = useRef<HTMLDivElement>(null);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const editorRef = useRef<ScenarioEditor | null>(null);
  const bindingRef = useRef<EditorBinding | null>(null);
  const sourceRef = useRef(source);
  const [runSource, setRunSource] = useState<string | null>(null);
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
  // An editor nobody has typed in is not a mistake yet.
  const diagnostics = useMemo(() => source.trim() ? props.scenario.diagnostics : [], [props.scenario.diagnostics, source]);
  const markers = useMemo(() => {
    const items = diagnosticsOf(diagnostics);
    if (source === runSource && failure?.site) {
      items.push({
        line: failure.site.line,
        column: failure.site.column,
        message: failure.message ?? failure.kind ?? "Scenario failed",
      });
    }
    return items;
  }, [diagnostics, failure, runSource, source]);

  useEffect(() => {
    sourceRef.current = source;
    bindingRef.current?.show(source);
  }, [source]);

  const [opened, setOpened] = useState<{ request?: number; shared?: boolean }>({});
  if (opened.request !== props.openRequest || opened.shared !== props.openShared) {
    setOpened({ request: props.openRequest, shared: props.openShared });
    if ((props.openRequest && props.openRequest !== opened.request) || (props.openShared && !opened.shared)) setEdited(true);
  }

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
    void import("./monacoEditor").then(({ createMonacoEditor }) => {
      if (cancelled || !hostRef.current) return;
      const editor = createMonacoEditor(hostRef.current, sourceRef.current);
      editorRef.current = editor;
      bindingRef.current = bindEditor(editor, (value) => {
        setEdited(true);
        setSource(value);
      });
      focusFromTextarea(editor, textareaRef.current, sourceRef.current);
      setEditorReady(true);
    }).catch((error: unknown) => {
      // A page left open across a deployment asks for a file that no longer exists.
      console.error("Scenario editor failed to load", error);
      if (!cancelled) setEditorFailed(true);
    });
    return () => {
      cancelled = true;
      bindingRef.current?.dispose();
      bindingRef.current = null;
      editorRef.current?.dispose();
      editorRef.current = null;
      setEditorReady(false);
    };
    // Monaco is created once for each opening.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  // Types and diagnostics can arrive while Monaco is still loading.
  useEffect(() => {
    if (editorReady && props.scenario.types) editorRef.current?.setTypes(props.scenario.types);
  }, [editorReady, props.scenario.types]);

  useEffect(() => {
    if (editorReady) editorRef.current?.setMarkers(markers);
  }, [editorReady, markers]);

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
    {open && <div className="scenario-body">
      <div className="scenario-row">
        <label htmlFor="scenario-example">Example</label>
        <select id="scenario-example" value={selected?.id ?? ""} onChange={(event) => void choose(event.target.value)}>
          <option value="">Choose an example</option>
          {available.map((example) => <option key={example.id} value={example.id}>{example.title}</option>)}
        </select>
        {selected && !selected.sampleId && <span className="scenario-guidance">This example needs its own firmware ELF. See the comment at the top.</span>}
        {pairedSample && props.loadedSampleId !== pairedSample.id && <button type="button" className="btn" disabled={!!props.firmwareReason || busy || props.running} aria-description={props.firmwareReason} onClick={() => void props.loadSample(pairedSample)}>Load firmware sample</button>}
      </div>
      {editorFailed && <p className="scenario-row" role="status">
        The code editor could not be loaded.
        <button type="button" className="btn" onClick={() => location.reload()}>Reload page</button>
      </p>}
      <div ref={hostRef} className="scenario-monaco" aria-hidden={!editorReady} />
      {!editorReady && <textarea ref={textareaRef} aria-label="Scenario source" className="scenario-textarea" spellCheck={false} value={source} onChange={(event) => { setEdited(true); setSource(event.target.value); }} />}
      <div className="scenario-row">
        <label htmlFor="scenario-seed">Seed</label>
        <input id="scenario-seed" inputMode="numeric" value={seed} onChange={(event) => setSeed(event.target.value)} aria-invalid={seedValue === null} />
        <label htmlFor="scenario-limit">Limit</label>
        <input id="scenario-limit" placeholder="10s default" value={limit} onChange={(event) => setLimit(event.target.value)} aria-invalid={limitTicks === null} />
        {!busy && <button type="button" className="btn" title="Runs from reset and stops the board at the end" disabled={runDisabled} onClick={() => { setRunSource(source); props.runScenario(source, { seed: seedValue!, limitTicks: limitTicks ?? undefined }); }}>Run scenario</button>}
      </div>
      {seedValue === null && <p role="alert">Seed must be a decimal u64.</p>}
      {limitTicks === null && <p role="alert">Limit must be a nonnegative time in ms or s.</p>}
      <ScenarioReport scenario={{ ...props.scenario, diagnostics }} tick={props.tick} sysClkHz={props.sysClkHz} outcome={outcome} onJump={jump} />
    </div>}
  </section>;
}
