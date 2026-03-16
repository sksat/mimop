/// <reference types="vitest" />
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import path from "path";

const wasmPkgPath = path.resolve(__dirname, "../pkg");

export default defineConfig({
  plugins: [react()],
  resolve: {
    alias: {
      "essiun-wasm": wasmPkgPath,
    },
  },
  worker: {
    resolve: {
      alias: {
        "essiun-wasm": wasmPkgPath,
      },
    },
  },
  server: {
    fs: {
      allow: [wasmPkgPath, "."],
    },
  },
  test: {
    globals: true,
    environment: "jsdom",
    setupFiles: ["./src/test-setup.ts"],
    exclude: ["**/e2e/**", "**/node_modules/**"],
  },
});
