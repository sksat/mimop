import "@testing-library/jest-dom/vitest";
// @ts-expect-error Node types are excluded from the browser app build.
import { CompressionStream as NodeCompressionStream, DecompressionStream as NodeDecompressionStream } from "node:stream/web";

if (!globalThis.CompressionStream) {
  Object.defineProperty(globalThis, "CompressionStream", { value: NodeCompressionStream });
}
if (!globalThis.DecompressionStream) {
  Object.defineProperty(globalThis, "DecompressionStream", { value: NodeDecompressionStream });
}
