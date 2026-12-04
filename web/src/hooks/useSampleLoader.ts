import { useCallback, useEffect, useRef, useState } from "react";
import type { Board } from "../wasm";
import { getSamplesForBoard, loadSample } from "../samples";
import type { Sample } from "../samples";

interface LoaderCallbacks {
  beginSampleLoad: (name: string) => boolean;
  failSampleLoad: (name: string, title: string, message: string) => void;
  loadElf: (bytes: Uint8Array, name: string) => void;
  retryLoad: () => void;
}

export function useSampleLoader(board: Board, callbacks: LoaderCallbacks) {
  const [samples, setSamples] = useState<Sample[]>([]);
  const [samplesError, setSamplesError] = useState(false);
  const [retryCount, setRetryCount] = useState(0);
  const failedSample = useRef<Sample | null>(null);
  const { beginSampleLoad, failSampleLoad, loadElf, retryLoad } = callbacks;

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

  const loadSelectedSample = useCallback(async (sample: Sample) => {
    if (!beginSampleLoad(sample.file)) return;
    try {
      const bytes = await loadSample(sample);
      failedSample.current = null;
      loadElf(bytes, sample.file);
    } catch (error) {
      failedSample.current = sample;
      failSampleLoad(sample.file, sample.title, error instanceof Error ? error.message : String(error));
    }
  }, [beginSampleLoad, failSampleLoad, loadElf]);

  const loadFile = useCallback((bytes: Uint8Array, name: string) => {
    failedSample.current = null;
    loadElf(bytes, name);
  }, [loadElf]);

  const retry = useCallback(() => {
    if (failedSample.current) {
      void loadSelectedSample(failedSample.current);
    } else {
      retryLoad();
    }
  }, [loadSelectedSample, retryLoad]);

  return { samples, samplesError, retrySamples, loadSelectedSample, loadFile, retry };
}
