import { afterEach, expect, it, vi } from "vitest";
import { newVersionAvailable } from "./newVersion";

const page = (entry: string) => `<!doctype html><script>0</script><script type="module" crossorigin src="/assets/${entry}"></script>`;
function serve(response: Partial<Response> | Error) {
  const fetch = vi.fn(async () => { if (response instanceof Error) throw response; return response as Response; });
  vi.stubGlobal("fetch", fetch);
  return fetch;
}
const text = (html: string) => ({ ok: true, text: async () => html });

afterEach(() => { vi.unstubAllGlobals(); document.head.replaceChildren(); });

it("finds another build on the server, without the cache", async () => {
  const entry = document.createElement("script");
  entry.type = "module";
  entry.setAttribute("src", "/assets/index-old.js");
  document.head.append(entry);
  const fetch = serve(text(page("index-new.js")));
  expect(await newVersionAvailable()).toBe(true);
  expect(fetch).toHaveBeenCalledWith("/", { cache: "no-store" });
  for (const answer of [text(page("index-old.js")), text("maintenance"), { ok: false }, new TypeError("offline")]) {
    serve(answer);
    expect(await newVersionAvailable()).toBe(false);
  }
});

it("does not ask when the page has no entry script", async () => {
  const fetch = serve(text(page("index-new.js")));
  expect(await newVersionAvailable()).toBe(false);
  expect(fetch).not.toHaveBeenCalled();
});
