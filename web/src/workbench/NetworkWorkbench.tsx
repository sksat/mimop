import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ThemePicker } from "../components/ThemePicker";
import { Logo } from "../components/Logo";
import { StatusBar } from "../components/StatusBar";
import { Controls } from "../components/Controls";
import { useBoardInput } from "../components/board/useBoardInput";
import { ConnectedComponents } from "../connected/ConnectedComponents";
import { useBootSettings, type BootSession } from "../hooks/useBootSettings";
import { useEmulatorWorker } from "../hooks/useEmulatorWorker";
import { useProject, type Replace } from "../hooks/useProject";
import { useNewVersion } from "../newVersion";
import type { OpenedProject } from "../projectState";
import { getSamplesForBoard, isSampleProject, type NetworkPlan, type Sample } from "../samples";
import { createNetworkSessions } from "../session/network";
import type { Transport } from "../session/transport";
import type { Board } from "../wasm";
import { Arrangement } from "./arrangement";
import { BoardArea } from "./BoardArea";
import type { View } from "./boardView";
import { BoardViewport, type Links } from "./BoardViewport";
import { networkMarks } from "./networkWiring";
import { ProjectPicker } from "./ProjectPicker";
import { RuntimeNotices } from "./Notices";
import { TerminalPanel } from "./TerminalPanel";

type Emulator = ReturnType<typeof useEmulatorWorker>;
type Settings = Partial<Pick<BootSession, "mmio" | "rom" | "speed">>;

interface Session<Pending> {
  session: { key: number; board: Board; opened: OpenedProject; network: NetworkPlan; settings?: Settings };
  pending?: Pending;
  settle: (next: Pending, error?: Error) => void;
  replace: (board: Board, opened?: OpenedProject, snapshot?: Uint8Array, home?: boolean, settings?: Required<Settings>) => Promise<void>;
}

/** Keeps the session of one board and loads its firmware. It draws nothing, so that the parent can share its state. */
const Member = memo(function Member({ index, plan, bytes, speed, sessions, report }: {
  index: number;
  plan: NetworkPlan["boards"][number];
  bytes: Uint8Array;
  speed?: BootSession["speed"];
  sessions: (index: number) => Transport;
  report: (index: number, emu: Emulator) => void;
}) {
  const boot = useBootSettings(plan.board, { speed: speed ?? 1, mmio: "strict", rom: null });
  const emu = useEmulatorWorker(plan.board, boot, false, useCallback(() => sessions(index), [sessions, index]));
  const { wasmReady, bootConfigReady, loadProject } = emu;
  const started = useRef(false);
  const [failed, setFailed] = useState<string>();
  useEffect(() => {
    if (!wasmReady || !bootConfigReady || started.current) return;
    started.current = true;
    const { file, components, usbPeer, fixedSysClock } = plan;
    void loadProject(bytes, file, components, (usbPeer ?? undefined) as Sample["peer"], fixedSysClock)
      .catch(error => setFailed(String(error)));
  }, [wasmReady, bootConfigReady, loadProject, bytes, plan]);
  useLayoutEffect(() => report(index, failed ? { ...emu, loadError: failed } : emu));
  return null;
});

/** One board on the surface, with its components. */
function MemberBoard({ plan, network, emu, arrangement }: {
  plan: NetworkPlan["boards"][number]; network: NetworkPlan; emu: Emulator; arrangement: Arrangement;
}) {
  const { id, board } = plan;
  const { boardInput } = useBoardInput(board, emu);
  const marks = useMemo(() => networkMarks(network, id), [network, id]);
  const cable = network.cables.find(({ boards }) => boards.includes(id));
  const ethernet = emu.inputCaps?.ethernet;
  return <div className="network-member" data-member={id}>
    <BoardArea board={board} input={boardInput} marks={marks} specs={plan.components}
      componentStatus={emu.busComponents.componentStatus}
      ledOn={emu.ledOn} ledRgb={emu.ledRgb} ledMask={emu.ledMask} gpio={emu.gpio}
      ethernet={ethernet && cable ? {
        board: id, capture: emu.capture, plugged: true, pending: false, linkMbps: emu.linkMbps,
        disabledReason: `The project connects it to ${cable.boards.filter(other => other !== id).join(" and ")}.`,
        onClear: emu.clearCapture, onCable: () => {},
      } : undefined} />
    <ConnectedComponents gpio={emu.gpio} board={board} componentStatus={emu.busComponents.componentStatus} config={emu.bootConfig}
      canvas={emu.canvas} input={boardInput} running={emu.running} layout={{ at: arrangement.at, id }} />
  </div>;
}

const noComponents: string[] = [];

/** Runs the boards of a project together and shows them on one surface. */
export function NetworkSession<Pending>({ session, pending, settle, replace }: Session<Pending>) {
  const { network, opened, settings } = session;
  const [sessions] = useState(() => createNetworkSessions(network));
  const [emus, setEmus] = useState<(Emulator | undefined)[]>(() => network.boards.map(() => undefined));
  const report = useCallback((index: number, emu: Emulator) =>
    setEmus(old => old[index] === emu ? old : old.with(index, emu)), []);
  const ready = emus.every(emu => emu?.loaded);
  const failed = emus.map(emu => emu?.loadError ?? emu?.error).find(Boolean);
  useEffect(() => {
    if (!pending) return;
    if (failed) settle(pending, Error(failed));
    else if (ready) settle(pending);
  }, [pending, ready, failed, settle]);
  const started = useRef(false);
  const run = emus[0]?.run;
  useEffect(() => {
    if (pending || !ready || !opened.run || started.current) return;
    started.current = true;
    run!();
  }, [pending, ready, opened.run, run]);
  return <>
    {network.boards.map((plan, index) => <Member key={plan.id} index={index} plan={plan} sessions={sessions} report={report}
      bytes={opened.parts![index]} speed={settings?.speed} />)}
    {!pending && emus.every(emu => emu !== undefined) &&
      <NetworkWorkbench opened={opened} network={network} emus={emus as Emulator[]} replace={replace} />}
  </>;
}

function NetworkWorkbench({ opened, network, emus, replace }: {
  opened: OpenedProject; network: NetworkPlan; emus: Emulator[]; replace: Session<unknown>["replace"];
}) {
  const [places] = useState(() => network.boards.map(({ id, at }) => ({ id, arrangement: new Arrangement({ at }) })));
  const [views] = useState(() => new Map<string, View>());
  const links = useMemo<Links>(() => ({ wires: network.wires, cables: network.cables.map(({ boards }) => boards) }), [network]);
  const [projects, setProjects] = useState<Sample[]>([]);
  useEffect(() => {
    let active = true;
    void getSamplesForBoard().then(items => { if (active) setProjects(items.filter(isSampleProject)); }, () => {});
    return () => { active = false; };
  }, []);

  const [first] = emus;
  const { board } = network.boards[0];
  const { targetSpeed } = first;
  const open: Replace = (board, project, snapshot, home) =>
    replace(board, project, snapshot, home, { speed: targetSpeed, mmio: "strict", rom: null });
  // The places of the boards cannot be saved, so they are no reason to ask before another project opens.
  const [loader] = useState(() => ({
    arrangement: new Arrangement(), source: { kind: "file" as const, name: opened.project.file, bytes: opened.bytes },
  }));
  const project = useProject({
    board, opened, loader, components: noComponents, draft: "", seed: "0", replace: open, linked: null,
    ready: true, loaded: true, sharedReady: false,
  });
  const runtime = emus.find(emu => emu.error) ?? emus.find(emu => emu.warning) ?? first;
  const halted = emus.find(emu => emu.halted);
  const loaded = emus.every(emu => emu.loaded);
  const updated = useNewVersion(project.failure?.message ?? runtime.error ?? undefined);
  return <div className="workbench" inert={project.busy}>
    <div className="workbench-toolbar" role="group" aria-label="Emulator controls">
      <h1 aria-label="mimop"><a href={import.meta.env.BASE_URL} aria-label="mimop start page" title="Start page" onClick={event => {
        if (event.ctrlKey || event.metaKey || event.shiftKey) return;
        event.preventDefault();
        project.home();
      }}><Logo /></a></h1>
      <div className="toolbar-setup">
        <ProjectPicker title={project.title} dirty={false} projects={projects} current={opened.sample?.id} disabled={project.busy}
          choose={project.choose} create={() => project.create(board)} open={project.open} />
        <div className="boot-status"><StatusBar state={halted ? "halted" : first.uiState} haltReason={halted?.haltReason} /></div>
      </div>
      <div className="toolbar-run">
        <Controls showHint={false} running={first.running} loaded={loaded} halted={!!halted} haltReason={halted?.haltReason}
          tick={first.tick} sysClkHz={first.sysClkHz} speed={first.speed} targetSpeed={targetSpeed}
          onRun={first.run} onPause={first.pause} onStep={first.step} onReset={() => emus.forEach(emu => emu.reset())}
          loadInProgress={project.busy} onSetTargetSpeed={first.setTargetSpeed} />
        <ThemePicker />
      </div>
    </div>
    <main className="workbench-main" data-view="Board">
      <section className="board-surface">
        <div className="notices">
          {updated ? <div className="notice notice-error" role="alert">
            <span>mimop has been updated, so this page can no longer load its files.</span>
            <button type="button" onClick={() => location.reload()}>Reload</button>
          </div> : project.failure && <div className="notice notice-error" role="alert">
            <span>{project.failure.message}</span>
            <button type="button" onClick={project.failure.retry}>Try again</button>
            <button type="button" onClick={project.dismiss}>Dismiss</button>
          </div>}
          <RuntimeNotices error={runtime.error} dismissError={runtime.dismissError} warning={runtime.warning}
            dismissWarning={() => emus.forEach(emu => emu.dismissWarning())} />
        </div>
        <BoardViewport views={views} arrangement={places[0].arrangement} board="network" inactive={false} places={places} links={links}>
          {network.boards.map((plan, index) => <MemberBoard key={plan.id} plan={plan} network={network} emu={emus[index]}
            arrangement={places[index].arrangement} />)}
        </BoardViewport>
      </section>
      <aside className="dock network-terminals" data-active={false}>
        {network.boards.map(({ id, board }, index) => {
          const emu = emus[index];
          return <TerminalPanel key={`${id}-${emu.loadId}`} title={id} board={board} scenarioBusy={false}
            usb={emu.inputCaps?.usb ? emu.usb ?? { cable: false, status: "detached" } : undefined} sendUsb={emu.sendUsb}
            pushUartRx={emu.pushUartRx} terminals={emu.terminals} rttAvailable={emu.rttAvailable} />;
        })}
      </aside>
    </main>
  </div>;
}
