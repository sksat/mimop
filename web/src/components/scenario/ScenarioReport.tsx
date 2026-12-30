import type { EventPayload } from "../../session/protocol";
import { diagnosticsOf, scenarioStatusLabel, type Failure, type Site } from "../../scenario/status";

interface Props {
  scenario: {
    status: string;
    result: Extract<EventPayload, { type: "scenario_done" }> | null;
    diagnostics: unknown[];
    error: string | null;
  };
  tick: number;
  sysClkHz: number;
  outcome: { failure?: Failure | null; warnings?: string[]; log?: Array<[number, string]> } | undefined;
  onJump: (site: Site) => void;
}

export function ScenarioReport({ scenario, tick, sysClkHz, outcome, onJump }: Props) {
  const failure = outcome?.failure;
  const diagnostics = diagnosticsOf(scenario.diagnostics);
  if (scenario.status === "idle" && !scenario.error && diagnostics.length === 0) return null;
  function siteButton(site: Site, key: string) {
    return <button key={key} type="button" className="scenario-site" onClick={() => onJump(site)}>
      scenario.ts:{site.line}:{site.column}
    </button>;
  }
  return <>
      <div className="scenario-result">
        <div role="status"><strong>{scenarioStatusLabel(scenario.status, scenario.result?.tick ?? tick, sysClkHz, scenario.result?.passed, failure?.kind)}</strong></div>
        {scenario.status === "running" && <span className="scenario-progress">at {(tick / sysClkHz * 1000).toFixed(2)} ms</span>}
        {scenario.error && <p role="alert">{scenario.error}</p>}
        {scenario.result && <pre className="scenario-report">{scenario.result.text}</pre>}
        {outcome?.log?.length ? <div><h3>Log</h3>{outcome.log.map(([tick, message], index) => <p key={index}>{(tick / sysClkHz * 1000).toFixed(2)} ms: {message}</p>)}</div> : null}
        {outcome?.warnings?.length ? <div><h3>Warnings</h3>{outcome.warnings.map((warning, index) => <p key={index}>{warning}</p>)}</div> : null}
        {failure?.site && siteButton(failure.site, "failure")}
        {failure?.pending?.length ? <div><h3>Pending waits</h3>{failure.pending.map((wait, index) => <p key={index}>{wait.description} (deadline: {wait.deadline ?? "none"}) {wait.site && siteButton(wait.site, `wait-${index}`)}</p>)}</div> : null}
        {failure?.uart_tail?.length ? <div><h3>UART tail</h3><pre>{JSON.stringify(failure.uart_tail, null, 2)}</pre></div> : null}
        {failure?.recent_gpio?.length ? <div><h3>Recent GPIO edges</h3>{failure.recent_gpio.map((edge, index) => <p key={index}>tick {edge.tick}: GPIO{edge.pin} {edge.level ? "rise" : "fall"}</p>)}</div> : null}
        {diagnostics.length > 0 && <div><h3>Diagnostics</h3>{diagnostics.map((marker, index) => <p key={index}>{siteButton({ file: "scenario.ts", line: marker.line, column: marker.column }, `diag-${index}`)} {marker.message}</p>)}</div>}
      </div>
  </>;
}
