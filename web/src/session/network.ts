import type { NetworkPlan } from "../samples";
import EmulatorWorker from "../worker/emulator.worker?worker";
import type { LoadFailed, MemberEvent } from "../worker/protocol";
import type { SessionCommand } from "./protocol";
import { workerAccess, type SessionEvent, type SessionStatus, type Transport } from "./transport";

const access: SessionStatus = {
  ...workerAccess,
  capabilities: { ...workerAccess.capabilities, boot: false, scenarios: false, saveState: false },
  reason: "Not available with several boards yet.",
};

interface Member {
  event(event: SessionEvent): void;
  closed(reason: string): void;
}

/** Gives each board of a network a session of its own. They share one worker, which ends with the last of them. */
export function createNetworkSessions(plan: NetworkPlan, start: () => Worker = () => new EmulatorWorker()) {
  let worker: Worker | undefined;
  let ready = false;
  const members = new Map<number, Member>();

  function end() {
    worker?.terminate();
    worker = undefined;
    ready = false;
  }
  function fail(reason: string) {
    end();
    const affected = [...members.values()];
    members.clear();
    for (const member of affected) member.closed(reason);
  }
  function open() {
    const next = worker = start();
    next.onerror = event => fail(event.message || "Emulator worker failed.");
    next.onmessage = ({ data }: MessageEvent<MemberEvent | LoadFailed | { type: "ready"; epoch: number }>) => {
      if ("member" in data) {
        const { member, event } = data;
        members.get(member)?.event(event);
        if (event.type === "frame") next.postMessage({ member, command: { type: "frame_return", buffer: event.buffer } }, [event.buffer]);
      } else if (data.type === "load_failed") fail(`Could not load the emulator: ${data.message}`);
      else {
        ready = true;
        next.postMessage({ type: "open_network", network: plan });
        for (const member of members.values()) member.event({ type: "ready", epoch: 0 });
      }
    };
  }

  return (index: number): Transport => {
    let status = access;
    const listeners = new Set<(event: SessionEvent) => void>();
    const changes = new Set<(status: SessionStatus) => void>();
    const member: Member = {
      event: event => listeners.forEach(listener => listener(event)),
      closed(reason) {
        if (status.connection.state === "closed") return;
        status = { ...status, connection: { state: "closed", reason } };
        for (const change of changes) change(status);
        listeners.clear();
        changes.clear();
      },
    };
    members.set(index, member);
    if (!worker) open();
    // The subscriber follows after this returns.
    else if (ready) queueMicrotask(() => member.event({ type: "ready", epoch: 0 }));
    return {
      get status() { return status; },
      send(command: SessionCommand) {
        if (status.connection.state === "open") worker?.postMessage({ member: index, command });
      },
      subscribe(listener, change) {
        listeners.add(listener);
        changes.add(change);
        return () => { listeners.delete(listener); changes.delete(change); };
      },
      close() {
        if (members.get(index) !== member) return;
        members.delete(index);
        member.closed("Emulator worker stopped.");
        if (!members.size) end();
      },
    };
  };
}
