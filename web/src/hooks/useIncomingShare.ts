import { useEffect, useState } from "react";
import { decodeShareFragment, isShareFragment, type SharedState } from "../share/link";

interface Incoming {
  status: "none" | "pending" | "ready" | "error";
  state?: SharedState;
  error?: string;
}

export function useIncomingShare(onReady?: (state: SharedState) => void): Incoming {
  const [incoming, setIncoming] = useState<Incoming>(() =>
    isShareFragment(location.hash) ? { status: "pending" } : { status: "none" },
  );

  useEffect(() => {
    const hash = location.hash;
    if (!isShareFragment(hash)) return;
    let active = true;
    void decodeShareFragment(hash).then(
      (state) => {
        if (active) {
          onReady?.(state);
          setIncoming({ status: "ready", state });
        }
      },
      (error) => {
        if (active) {
          setIncoming({
            status: "error",
            error: error instanceof Error ? error.message : String(error),
          });
        }
      },
    ).finally(() => {
      if (active) {
        history.replaceState(history.state, "", `${location.pathname}${location.search}`);
      }
    });
    return () => { active = false; };
  }, [onReady]);

  useEffect(() => {
    const onHashChange = () => {
      if (isShareFragment(location.hash)) location.reload();
    };
    window.addEventListener("hashchange", onHashChange);
    return () => window.removeEventListener("hashchange", onHashChange);
  }, []);

  return incoming;
}
