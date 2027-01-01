import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { fetchNewFile } from "./fetchNewFile";

const answers = (...statuses: number[]) => {
  const mock = vi.fn();
  for (const status of statuses) mock.mockResolvedValueOnce(new Response(null, { status }));
  vi.stubGlobal("fetch", mock);
  return mock;
};

beforeEach(() => { vi.useFakeTimers(); });
afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals(); });

it("tries again after a server error", async () => {
  const fetched = answers(500, 503, 200);
  const response = fetchNewFile("/a.wasm");
  await vi.runAllTimersAsync();
  expect((await response).status).toBe(200);
  expect(fetched).toHaveBeenCalledTimes(3);
});

it("reports a file that the host does not have at once", async () => {
  const fetched = answers(404);
  await expect(fetchNewFile("/a.wasm")).rejects.toThrow("HTTP 404 for /a.wasm");
  expect(fetched).toHaveBeenCalledTimes(1);
});

it("gives up on an error that stays", async () => {
  const fetched = answers(500, 500, 500, 500, 500);
  const failed = expect(fetchNewFile("/a.wasm")).rejects.toThrow("HTTP 500");
  await vi.runAllTimersAsync();
  await failed;
  expect(fetched).toHaveBeenCalledTimes(5);
});
