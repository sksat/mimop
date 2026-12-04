import { describe, expect, it } from "vitest";
import { fromBase64Url, toBase64Url } from "./base64url";

describe("base64url", () => {
  it("round trips bytes without padding", () => {
    const bytes = new Uint8Array([0, 127, 255, 251]);
    const encoded = toBase64Url(bytes);
    expect(encoded).toMatch(/^[A-Za-z0-9_-]+$/);
    expect(fromBase64Url(encoded)).toEqual(bytes);
  });
  it.each(["a=", "a+", "a/", "a!", "a", "abcde"])("rejects %s", (value) => {
    expect(() => fromBase64Url(value)).toThrow();
  });
});
