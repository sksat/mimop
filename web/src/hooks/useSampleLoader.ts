import { Arrangement, type Layout } from "../workbench/arrangement";
import { nativeToken } from "../session/websocket";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { Board } from "../wasm";
import { getSamplesForBoard, isSampleProject, loadSample, loadSampleScenario, type Sample } from "../samples";
import type { OpenedProject } from "../projectState";

interface LoaderCallbacks {
  beginSampleLoad: (name: string) => boolean;
  failSampleLoad: (name: string, title: string, message: string) => void;
  loadElf: (bytes: Uint8Array, name: string) => void;
  loadProject: (bytes: Uint8Array, name: string, specs: string[], peer?: Sample["peer"], fixedSysClock?: boolean) => Promise<void>;
  retryLoad: () => void;
  loadError?: string | null;
  components?: string[];
  capabilities?: { firmware:boolean };
  remoteProject?: import("../session/transport").ConnectSnapshot["project"];
}

export function useSampleLoader(
  board: Board,
  callbacks: LoaderCallbacks,
  offerDraft?: (source: string) => void,
  shared?: Layout,
  opened?: OpenedProject,
) {
  const [arrangement,setArrangement] = useState(() => new Arrangement(shared ?? {at:opened?.project.at}));
  const [remote, setRemote] = useState<LoaderCallbacks["remoteProject"]>();
  if (remote !== callbacks.remoteProject) {
    setRemote(callbacks.remoteProject);
    if (callbacks.remoteProject) setArrangement(new Arrangement(callbacks.remoteProject));
  }
  const [source, setSource] = useState<
    { kind: "sample"; sample: Sample; bytes?:Uint8Array } | { kind: "file"; name: string; bytes: Uint8Array } | null
  >(() => !opened ? null : opened.sample
    ? {kind:"sample", sample:opened.sample, bytes:opened.bytes}
    : {kind:"file", name:opened.project.file, bytes:opened.bytes});
  const [pendingSampleId, setPendingSampleId] = useState<string>();
  const [samples, setSamples] = useState<Sample[]>([]);
  const [samplesError, setSamplesError] = useState(false);
  const [retryCount, setRetryCount] = useState(0);
  const failedSample = useRef<Sample | null>(null);
  const { beginSampleLoad, failSampleLoad, loadElf, loadProject, retryLoad, loadError } = callbacks;
  const components = useRef<string[]>([]);
  useLayoutEffect(() => { components.current = callbacks.components ?? []; });
  const [projects,setProjects] = useState<Sample[]>([]);

  useEffect(() => {
    if (nativeToken && !callbacks.capabilities?.firmware) return;
    let active = true;
    void getSamplesForBoard()
      .then((items) => {
        if (active) {
          setProjects(items.filter(isSampleProject));
          setSamples(items.filter(item=>item.boards.includes(board) && !isSampleProject(item)));
          setSamplesError(false);
        }
      })
      .catch(() => {
        if (active) setSamplesError(true);
      });
    return () => {
      active = false;
    };
  }, [board, retryCount, callbacks.capabilities?.firmware]);
  const retrySamples = useCallback(() => setRetryCount((count) => count + 1), []);

  const loadSelectedSample = useCallback(
    async (sample: Sample, wiring?: string[], skipDraft = false, keepLayout = false) => {
      if (!beginSampleLoad(sample.file)) return false;
      setPendingSampleId(sample.id);
      try {
        const [bytes, draft] = await Promise.all([
          loadSample(sample),
          sample.scenario && !skipDraft ? loadSampleScenario(sample.scenario) : undefined,
        ]);
        const project = isSampleProject(sample);
        await loadProject(bytes, sample.file, wiring ?? (project ? sample.components ?? [] : components.current), wiring ? sample.peer : undefined, sample.fixedSysClock);
        if (draft !== undefined) offerDraft?.(draft);
        failedSample.current = null;
        if (project && !keepLayout) setArrangement(new Arrangement({at:sample.at}));
        setSource({ kind: "sample", sample, bytes });

        return true;
      } catch (error) {
        // failSampleLoad restores the previously loaded firmware, so its
        // source stays shareable.
        failedSample.current = sample;
        failSampleLoad(sample.file, sample.title, error instanceof Error ? error.message : String(error));
        return false;
      } finally {
        setPendingSampleId(undefined);
      }
    },
    [beginSampleLoad, failSampleLoad, loadProject, offerDraft],
  );

  const loadFile = useCallback(
    (bytes: Uint8Array, name: string, fixedSysClock = false) => {
      failedSample.current = null;
      setSource({ kind: "file", name, bytes });
      if (fixedSysClock) void loadProject(bytes, name, components.current, undefined, true);
      else loadElf(bytes, name);
    },
    [loadElf, loadProject],
  );

  const loadSampleById = useCallback(
    async (id: string, wiring?: string[], skipDraft = false): Promise<Sample | false> => {
      const sample = (await getSamplesForBoard(board)).find((item) => item.id === id);
      if (!sample) return false;
      if (!(await loadSelectedSample(sample, wiring, skipDraft, !!shared))) {
        throw new Error(`Could not load the shared sample "${id}".`);
      }
      return sample;
    },
    [board, loadSelectedSample, shared],
  );

  const fetchSampleById = useCallback(
    async (id: string): Promise<{ sample: Sample; bytes: Uint8Array } | false> => {
      const sample = (await getSamplesForBoard(board)).find((item) => item.id === id);
      return sample ? { sample, bytes: await loadSample(sample) } : false;
    },
    [board],
  );
  const rememberAttachedSample = useCallback((sample: Sample) => setSource({ kind: "sample", sample }), []);
  const rememberAttachedFile = useCallback(
    (name: string, bytes: Uint8Array) => setSource({ kind: "file", name, bytes }),
    [],
  );

  const retry = useCallback(() => {
    if (failedSample.current) {
      void loadSelectedSample(failedSample.current);
    } else {
      retryLoad();
    }
  }, [loadSelectedSample, retryLoad]);

  return {
    samples, projects,
    arrangement, samplesError,
    pendingSampleId,
    retrySamples,
    loadSelectedSample,
    loadSampleById,
    fetchSampleById,
    rememberAttachedSample,
    rememberAttachedFile,
    loadFile,
    source: loadError ? null : source,
    retry,
  };
}
export type Source = ReturnType<typeof useSampleLoader>["source"];
