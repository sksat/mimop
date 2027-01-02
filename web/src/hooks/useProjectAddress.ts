import { useEffect, useEffectEvent, useRef } from "react";
import { boardUrl } from "../boards";
import { isSampleProject } from "../samples";
import { nativeToken } from "../session/websocket";
import { addressFragment, shareState, type ProjectState } from "../share/currentState";

const OWN = "mimopAddress";

/** Whether this page wrote the address, so that a reload differs from opening a link. */
export function isOwnAddress() {
  return !!history.state?.[OWN];
}

const WAIT_MS = 300;

interface Options extends ProjectState {
  /** The address still describes something that is not on the screen yet. */
  hold: boolean;
  /** The project is as its sample gives it, apart from the settings of the emulator. */
  unchanged: boolean;
}

/** Keep the project in the address, so that a reload or a bookmark opens it again. */
export function useProjectAddress({ hold, unchanged, ...project }: Options) {
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const latest = useRef(0);
  const write = useEffectEvent(async () => {
    timer.current = undefined;
    if (hold) return;
    const turn = ++latest.current;
    const state = shareState(project);
    const sample = project.source?.kind === "sample" && state.sample ? project.source.sample : undefined;
    const settings = project.targetSpeed !== 1 || state.mmio || state.rom || state.adc;
    const contents = state.sample || state.elf || state.scn || state.seed || state.title || state.layout || state.components?.length || state.missing ||
      (project.loaded && !project.source);
    let fragment = "";
    if (settings || (contents && !unchanged)) {
      try { fragment = await addressFragment(state); }
      catch { return; }
    }
    if (turn !== latest.current) return;
    const url = boardUrl(project.board, sample && isSampleProject(sample) ? sample.id : undefined);
    url.hash = fragment;
    if (url.href !== location.href) history.replaceState({ ...history.state, [OWN]: true }, "", url);
  });
  const { board, title, source, loaded, fileName, arrangement, targetSpeed, scenario, seed, analog, liveBoot, bootConfig } = project;
  useEffect(() => {
    // Changes can come faster than browsers let a page write its address.
    if (!nativeToken && !hold) timer.current ??= setTimeout(() => void write(), WAIT_MS);
  }, [hold, unchanged, board, title, source, loaded, fileName, arrangement, targetSpeed, scenario, seed, analog, liveBoot, bootConfig]);
  useEffect(() => {
    const schedule = () => { timer.current ??= setTimeout(() => void write(), WAIT_MS); };
    if (!nativeToken) return arrangement?.subscribe(schedule);
  }, [arrangement]);
  useEffect(() => () => {
    clearTimeout(timer.current);
    timer.current = undefined;
    latest.current++;
  }, []);
}
