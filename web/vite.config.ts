import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import path from "path";

const scenarioPkgPath = path.resolve(__dirname, "./bindings/pkg-scenario");
const wasmPkgPath = path.resolve(__dirname, "./bindings/pkg");

export default defineConfig({
  plugins: [react()],
  resolve: {
    alias: {
      "essiun-wasm": wasmPkgPath,
      "essiun-wasm-scenario": scenarioPkgPath,
    },
  },
  server: {
    fs: {
      allow: [wasmPkgPath, scenarioPkgPath, path.resolve(__dirname, ".."), "."],
    },
  },
  test: {
    globals: true,
    environment: "jsdom",
    setupFiles: ["./src/test-setup.ts"],
    exclude: ["**/e2e/**", "**/node_modules/**"],
  },
});
