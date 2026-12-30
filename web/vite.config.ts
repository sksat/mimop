import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import { existsSync } from "node:fs";
import path from "path";

const scenarioPkgPath = path.resolve(__dirname, "./bindings/pkg-scenario");
const wasmPkgPath = path.resolve(__dirname, "./bindings/pkg");

export default defineConfig({
  plugins: [react()],
  resolve: {
    alias: {
      ...(existsSync("src/components/board/public.ts") ? {
        "@mimop/component-view/component-view.css": path.resolve("packages/component-view/src/component-view.css"),
        "@mimop/component-view": path.resolve("src/components/controls.ts"),
      } : {}),
      "mimop-wasm": wasmPkgPath,
      "mimop-wasm-scenario": scenarioPkgPath,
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
