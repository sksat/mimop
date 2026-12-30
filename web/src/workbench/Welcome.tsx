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
  const blink = samples.find(sample => sample.id === "rp2040-blink");
  const [queued, setQueued] = useState(false);
  const submitted = useRef(false);
  useEffect(() => {
    if (queued && !submitted.current && !initializing && !busy && blink) {
      submitted.current = true;
      start(blink);
    }
  }, [queued, initializing, busy, blink, start]);
  return <section className="welcome">
    <h2>Run microcontroller firmware in the browser</h2>
    <button className="btn btn-run" disabled={queued || failed || (busy && !initializing)}
      onClick={() => setQueued(true)}><Icon name="run" /> Run Blink</button>
    {consoleProject && <button disabled={busy || initializing || queued} onClick={()=>start(consoleProject)}>Open game console</button>}
    <button disabled={initializing} popoverTarget="project-menu">Projects</button>
    <button disabled={busy || initializing} onClick={chooseFile}>Choose file</button>
    <button disabled={busy || initializing} onClick={chooseBoard}>Change board</button>
  </section>;
}
