import { useCallback, useState } from "react";
import { readDraft, writeDraft } from "../scenario/options";

export function useScenarioDraft(board: string, status: string | undefined) {
  const [draft, setDraft] = useState(() => ({ board, source: readDraft(board), touched: false }));
  const current = draft.board === board ? draft : { board, source: readDraft(board), touched: false };
  const editSource = useCallback((value: string) => {
    setDraft({ board, source: value, touched: true });
    writeDraft(board, value);
  }, [board]);
  const showShared = useCallback((value: string) => {
    setDraft({ board, source: value, touched: true });
  }, [board]);
  const busy = status === "running" || status === "loading-module";
  return { source: current.source, setSource: editSource, showShared, touched: current.touched, markTouched: () => setDraft({ ...current, touched: true }), busy };
}
