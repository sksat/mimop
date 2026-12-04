import { useEffect, useState } from "react";
import { readDraft, writeDraft } from "../scenario/options";

export function useScenarioDraft(board: string, status: string | undefined) {
  const [source, setSource] = useState(() => readDraft(board));
  useEffect(() => { writeDraft(board, source); }, [board, source]);
  const busy = status === "running" || status === "loading-module";
  return { source, setSource, busy };
}
