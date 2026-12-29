import { Icon } from "../components/Icon";
import type { Sample } from "../samples";

export function Welcome({ samples, busy, start, chooseFile, chooseBoard }: {
  samples: Sample[];
  busy: boolean;
  start: (sample: Sample) => void;
  chooseFile: () => void;
  chooseBoard: () => void;
}) {
  const blink = samples.find(sample => sample.id === "rp2040-blink");
  return <section className="welcome">
    <h2>Run microcontroller firmware in the browser</h2>
    <button className="btn btn-run" disabled={busy || !blink}
      onClick={() => blink && start(blink)}><Icon name="run" /> Run Blink</button>
    <button popoverTarget="firmware-menu">Other samples</button>
    <button disabled={busy} onClick={chooseFile}>Choose ELF file</button>
    <button disabled={busy} onClick={chooseBoard}>Change board</button>
  </section>;
}
