import { DOCS_URL } from "../links";
import { useEffect, useRef, useState } from "react";
import { Icon } from "../components/Icon";
import type { Sample } from "../samples";

export function Welcome({ samples, consoleProject, busy, initializing, failed, start, chooseFile, chooseBoard }: {
  samples: Sample[];
  consoleProject?: Sample;
  busy: boolean;
  initializing: boolean;
  failed: boolean;
  start: (sample: Sample) => void;
  chooseFile: () => void;
  chooseBoard: () => void;
}) {
  // A checkout can be built without the game's toolchain.
  const missing = samples.length > 0 && !consoleProject;
  const first = consoleProject ?? samples.find(sample => sample.id === "rp2040-blink");
  const [queued, setQueued] = useState(false);
  const submitted = useRef(false);
  useEffect(() => {
    if (queued && !submitted.current && !initializing && !busy && first) {
      submitted.current = true;
      start(first);
    }
  }, [queued, initializing, busy, first, start]);
  return <section className="welcome">
    <h2>Run microcontroller firmware in the browser</h2>
    <button className="btn btn-run" disabled={queued || failed || (busy && !initializing)}
      onClick={() => setQueued(true)}><Icon name="run" /> {missing ? "Run Blink" : "Run DMA Pico game"}</button>
    <button disabled={initializing} popoverTarget="project-menu">Projects</button>
    <button disabled={busy || initializing} onClick={chooseFile}>Choose file</button>
    <button disabled={busy || initializing} onClick={chooseBoard}>Change board</button>
    <a href={DOCS_URL} target="_blank" rel="noreferrer">Documentation</a>
  </section>;
}
