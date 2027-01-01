import { useEffect, useState } from "react";

const entryOf = (html: Document) => Array.from(html.querySelectorAll('script[type="module"][src]')).at(-1)?.getAttribute("src") ?? undefined;

/** Whether the server has another build than this page. A deployment removes the files that an older page still loads. */
export async function newVersionAvailable(): Promise<boolean> {
  const running = entryOf(document);
  if (!running) return false;
  try {
    const response = await fetch(import.meta.env.BASE_URL, { cache: "no-store" });
    if (!response.ok) return false;
    const latest = entryOf(new DOMParser().parseFromString(await response.text(), "text/html"));
    return latest !== undefined && latest !== running;
  } catch {
    return false;
  }
}

/** Looks for a new version when something fails to load. */
export function useNewVersion(failure: string | null | undefined) {
  const [available, setAvailable] = useState(false);
  useEffect(() => {
    if (!failure || available) return;
    let active = true;
    void newVersionAvailable().then(found => { if (active && found) setAvailable(true); });
    return () => { active = false; };
  }, [failure, available]);
  return available;
}
