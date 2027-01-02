import { useEffect, useEffectEvent, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { changed, type OpenedProject } from "../projectState";
import { getSamplesForBoard, isSampleProject, loadSample, loadSampleScenario, type Sample } from "../samples";
import { MAX_ARCHIVE } from "../projectZip";
import type { Board } from "../wasm";
import type { useSampleLoader } from "./useSampleLoader";

export type Replace = (board: Board, project?: OpenedProject, snapshot?: Uint8Array, home?: boolean) => Promise<void>;

interface Options {
  board: Board;
  opened?: OpenedProject;
  loader: Pick<ReturnType<typeof useSampleLoader>, "source" | "arrangement">;
  components: string[];
  fixedSysClock?: boolean;
  draft: string;
  seed: string;
  replace: Replace;
  linked: string | null;
  ready: boolean;
  loaded: boolean;
  sharedReady: boolean;
  sharedTitle?: string;
}

type Request =
  | { board: Board; snapshot?: Uint8Array; home?: boolean }
  | { file: File }
  | { sample: Sample; run: boolean }
  | { id: string };

export function useProject({
  board, opened, loader, components, fixedSysClock, draft, seed, replace, linked, ready, loaded, sharedReady, sharedTitle,
}: Options) {
  const { source, arrangement } = loader;
  const title = opened?.project.title ?? sharedTitle ??
    (source?.kind === "sample" && isSampleProject(source.sample) ? source.sample.title : "Untitled");
  const moves = useSyncExternalStore(arrangement.subscribe, arrangement.snapshot);
  const bytes = source?.bytes;
  const contents = useMemo(() => ({ board, bytes, components, moves, draft, seed }),
    [board, bytes, components, moves, draft, seed]);
  const [saved, setSaved] = useState(() => opened ? contents :
    { ...contents, components: [], moves: "", draft: "", seed: "0" });
  const [shareApplied, setShareApplied] = useState(false);
  if (sharedReady && !shareApplied) {
    setShareApplied(true);
    setSaved(contents);
  }
  const [asOpened] = useState(contents);
  const unchanged = useMemo(() => !!opened?.sample && !changed(asOpened, contents, false), [opened, asOpened, contents]);
  const dirty = useMemo(() => changed(saved, contents, !opened), [saved, contents, opened]);
  const [pending, setPending] = useState<Request>();
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<{ message: string; request: Request }>();

  const save = source && loaded ? async () => {
    const { saveProjectFile } = await import("../projectFiles");
    const done = await saveProjectFile(board, title, source, components, arrangement, draft, seed, fixedSysClock);
    if (done) setSaved(contents);
    return done;
  } : undefined;

  async function open(request: Request) {
    if ("board" in request) return replace(request.board, undefined, request.snapshot, request.home);
    if ("file" in request) {
      const { file } = request;
      if (file.size > MAX_ARCHIVE) throw Error("Project is too large.");
      const { openProject } = await import("../projectFiles");
      const data = await openProject(board, new Uint8Array(await file.arrayBuffer()), file.name);
      return replace(data.project.boards[0], data);
    }
    const sample = "sample" in request ? request.sample :
      (await getSamplesForBoard()).find(item => item.id === request.id && isSampleProject(item));
    if (!sample) throw Error(`Unknown project "${linked}".`);
    const [bytes, draft, parts] = await Promise.all([
      loadSample(sample), sample.scenario ? loadSampleScenario(sample.scenario) : undefined,
      sample.parts && Promise.all(sample.parts.map(loadSample)),
    ]);
    return replace(sample.network?.boards[0].board ?? sample.boards[0], { sample, project: sample, bytes, parts, draft, run: "run" in request && request.run });
  }

  function proceed(request: Request) {
    if (!ready || busy) return;
    setFailure(undefined);
    setBusy(true);
    void open(request).catch(error => {
      const reason = error instanceof Error ? error.message : String(error);
      const name = "sample" in request ? "sample " + request.sample.title :
        "file" in request ? request.file.name : "project";
      setFailure({ message: `Could not load ${name}: ${reason}`, request });
    }).finally(() => setBusy(false));
  }

  function ask(request: Request) {
    if (dirty) setPending(request);
    else proceed(request);
  }

  const tried = useRef(false);
  const followLink = useEffectEvent((id: string) => proceed({ id }));
  useEffect(() => {
    if (ready && linked !== null && !tried.current) {
      tried.current = true;
      followLink(linked);
    }
  }, [linked, ready]);

  return {
    title, dirty, unchanged, save, busy,
    failure: failure && { message: failure.message, retry: () => ask(failure.request) },
    dismiss: () => setFailure(undefined),
    open: (file: File) => ask({ file }),
    choose: (sample: Sample, run = false) => ask({ sample, run }),
    create: (board: Board, snapshot?: Uint8Array) => ask({ board, snapshot }),
    home: () => ask({ board: "pico", home: true }),
    finish: pending ? (confirmed: boolean) => {
      setPending(undefined);
      if (confirmed) proceed(pending);
    } : undefined,
  };
}
