import { isKnownBoard } from "../boards";
import { nativeReady, selectSharedBoard } from "../nativeBoard";
import { nativeToken } from "../session/websocket";
import { useCallback, useEffect, useState } from "react";
import type { Board } from "../wasm";
import { decodeShareFragment, isShareFragment, type SharedState } from "../share/link";

interface Incoming {
  status: "none" | "pending" | "ready" | "error";
  state?: SharedState;
  error?: string;
}

function removeFragment() {
  history.replaceState(history.state, "", `${location.pathname}${location.search}`);
}

export function useIncomingShare(board: Board, onReady?: (board: Board) => void) {
  const [incoming, setIncoming] = useState<Incoming>(() => {
    if (isShareFragment(location.hash)) return { status: "pending" };
    const id = new URLSearchParams(location.search).get("board");
    if (!nativeToken && id && !isKnownBoard(id)) {
      return { status: "error", error: `Unknown board ${id}. Connect its native runner.` };
    }
    return { status: "none" };
  });
  const [consumed, setConsumed] = useState(false);
  const [dismissedError, setDismissedError] = useState(false);
  const dismissError = useCallback(() => setDismissedError(true), []);
  const consume = useCallback(() => setConsumed(true), []);

  useEffect(() => {
    const hash = location.hash;
    if (!isShareFragment(hash)) return;
    let active = true;
    void (nativeToken ? nativeReady() : Promise.resolve()).then(async () => {
      const state = await decodeShareFragment(hash);
      if (active && nativeToken) await selectSharedBoard(state.board);
      return state;
    }).then(
      (state) => {
        if (active) {
          if (nativeToken) removeFragment();
          onReady?.(state.board);
          setIncoming({ status: "ready", state });
        }
      },
      (error) => {
        if (!active) return;
        removeFragment();
        setIncoming({ status: "error", error: error instanceof Error ? error.message : String(error) });
      },
    );
    return () => { active = false; };
  }, [onReady]);

  useEffect(() => {
    const onHashChange = () => {
      if (isShareFragment(location.hash)) location.reload();
    };
    window.addEventListener("hashchange", onHashChange);
    return () => window.removeEventListener("hashchange", onHashChange);
  }, []);

  return {
    gate: incoming.status === "pending" ||
      (incoming.status === "ready" && !consumed && board !== incoming.state?.board),
    stateToApply: consumed ? undefined : incoming.state,
    error: incoming.status === "error" && !dismissedError ? incoming.error : undefined,
    dismissError,
    consume,
  };
}
