import { Arrangement, type Layout } from "../workbench/arrangement";
import { useCallback, useEffect, useRef, useState } from "react";
import type { Board } from "../wasm";
import { getSamplesForBoard, loadSample, loadSampleScenario } from "../samples";
import type { Sample } from "../samples";

interface LoaderCallbacks {
  beginSampleLoad: (name: string) => boolean;
  failSampleLoad: (name: string, title: string, message: string) => void;
  loadElf: (bytes: Uint8Array, name: string) => void;
  loadProject: (bytes: Uint8Array, name: string, specs: string[]) => Promise<void>;
  retryLoad: () => void;
  loadError?: string | null;
  components?: string[];
}

export function useSampleLoader(
  board: Board,
  callbacks: LoaderCallbacks,
  offerDraft?: (source: string) => void,
  shared?: Layout,
  onScenario?: (draft:string,seed:string)=>void,
) {
  const [arrangement,setArrangement] = useState(() => new Arrangement(shared));
  const [source, setSource] = useState<
    { kind: "sample"; sample: Sample; bytes?:Uint8Array } | { kind: "file"; name: string; bytes: Uint8Array; title?:string } | null
  >(null);
  const [pendingSampleId, setPendingSampleId] = useState<string>();
  const [samples, setSamples] = useState<Sample[]>([]);
  const [samplesError, setSamplesError] = useState(false);
  const [retryCount, setRetryCount] = useState(0);
  const failedSample = useRef<Sample | null>(null);
  const { beginSampleLoad, failSampleLoad, loadElf, loadProject, retryLoad, loadError } = callbacks;
  const components = useRef<string[]>([]);
  components.current = callbacks.components ?? [];
  const sampleComponents = useRef<string[]>([]);

  useEffect(() => {
    let active = true;
    void getSamplesForBoard(board)
      .then((items) => {
        if (active) {
          setSamples(items);
          setSamplesError(false);
        }
      })
      .catch(() => {
        if (active) setSamplesError(true);
      });
    return () => {
      active = false;
    };
  }, [board, retryCount]);
  const retrySamples = useCallback(() => setRetryCount((count) => count + 1), []);

  const loadSelectedSample = useCallback(
    async (sample: Sample, wiring?: string[], skipDraft = false, layout?: Layout) => {
      if (!beginSampleLoad(sample.file)) return false;
      setPendingSampleId(sample.id);
      try {
        const [bytes, draft] = await Promise.all([
          loadSample(sample),
          sample.scenario && !skipDraft ? loadSampleScenario(sample.scenario) : undefined,
        ]);
        const own = sample.components ?? [];
        // A sample without wiring keeps the components the user added, but not those of the sample before it.
        const kept = own.length ? own : components.current.filter((spec) => !sampleComponents.current.includes(spec));
        await loadProject(bytes, sample.file, wiring ?? kept);
        sampleComponents.current = own;
        if (draft !== undefined) offerDraft?.(draft);
        failedSample.current = null;
        setArrangement(new Arrangement(layout ?? {at:sample.at, only:sample.componentsOnly}));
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
    (bytes: Uint8Array, name: string, layout?: Layout) => {
      setArrangement(new Arrangement(layout));
      failedSample.current = null;
      setSource({ kind: "file", name, bytes });
      loadElf(bytes, name);
    },
    [loadElf],
  );

  const openFile = async (data:Uint8Array,name:string) => {
    if (!/\.(zip|toml)$/i.test(name)) return loadFile(data,name);
    const {openProject} = await import("../projectFiles");
    const {project,bytes,draft} = await openProject(board,data,name);
    await loadProject(bytes,project.file,project.components);
    failedSample.current = null;
    sampleComponents.current = project.components;
    setArrangement(new Arrangement({at:project.at,only:project.componentsOnly}));
    setSource({kind:"file",name:project.file,bytes,title:project.title});
    onScenario?.(draft ?? "",project.seed ?? "0");
  };

  const loadSampleById = useCallback(
    async (id: string, wiring?: string[], skipDraft = false): Promise<Sample | false> => {
      const sample = (await getSamplesForBoard(board)).find((item) => item.id === id);
      if (!sample) return false;
      if (!(await loadSelectedSample(sample, wiring, skipDraft, shared))) {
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
    samples,
    arrangement, samplesError,
    pendingSampleId,
    retrySamples,
    loadSelectedSample,
    loadSampleById,
    fetchSampleById,
    rememberAttachedSample,
    rememberAttachedFile,
    openFile, loadFile,
    source: loadError ? null : source,
    retry,
  };
}
export type Source = ReturnType<typeof useSampleLoader>["source"];
