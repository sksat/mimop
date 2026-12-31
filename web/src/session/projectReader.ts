import type { ProjectRead, ReadProject } from "../worker/protocol";

interface Waiting { source: string; resolve: (json: string) => void; reject: (error: Error) => void }

/**
 * Has an emulator worker read mimop.toml, so the page needs no WebAssembly.
 * A request outlives the worker it was sent to: the next one answers it.
 */
export function createProjectReader(start: () => () => void) {
  const waiting = new Map<number, Waiting>();
  const workers = new Map<object, ((request: ReadProject) => void) | undefined>();
  let nextId = 0;
  let stop: (() => void) | undefined;

  function settle(id: number) {
    const request = waiting.get(id);
    waiting.delete(id);
    if (!waiting.size) {
      stop?.();
      stop = undefined;
    }
    return request;
  }
  function startIfAlone() {
    if (!workers.size && waiting.size) stop = start();
  }
  const ask = (id: number, source: string) =>
    [...workers.values()].find(post => post)?.({ type: "read_project", id, source });

  return {
    read(source: string) {
      return new Promise<string>((resolve, reject) => {
        const id = nextId++;
        waiting.set(id, { source, resolve, reject });
        // A native session has no worker.
        startIfAlone();
        ask(id, source);
      });
    },
    starting: (worker: object) => { workers.set(worker, undefined); },
    ready(worker: object, post: (request: ReadProject) => void) {
      workers.set(worker, post);
      for (const [id, { source }] of waiting) post({ type: "read_project", id, source });
    },
    answer({ id, json, error }: ProjectRead) {
      const request = settle(id);
      if (json === undefined) request?.reject(new Error(error));
      else request?.resolve(json);
    },
    gone(worker: object, failure?: string) {
      if (!workers.delete(worker)) return;
      if (failure !== undefined && !workers.size) {
        for (const id of [...waiting.keys()]) settle(id)?.reject(new Error(failure));
      } else {
        for (const [id, { source }] of waiting) ask(id, source);
        // The next session, if there is one, starts its worker right after this.
        setTimeout(startIfAlone);
      }
    },
  };
}
