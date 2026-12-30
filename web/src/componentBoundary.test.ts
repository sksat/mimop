import { expect, it } from "vitest";
import ts from "typescript";
import manifest from "../packages/component-view/package.json";

const sources = import.meta.glob<string>(
  ["./**/*.{ts,tsx}", "../{component-test,e2e,scripts}/**/*.{ts,tsx,mjs}", "../packages/component-view/{src,demo}/**/*.{ts,tsx}"],
  { eager: true, query: "?raw", import: "default" },
);

it("keeps the component library independent and its private modules local", () => {
  const root = new URL("../packages/component-view/src/", import.meta.url);
  expect(Object.keys(sources)).toContain("../packages/component-view/src/index.ts");
  expect(Object.keys(sources)).toContain("./App.tsx");
  const entries = Object.keys(manifest.exports).map(key => manifest.name + key.slice(1));
  const violations: string[] = [];
  for (const [path, source] of Object.entries(sources)) {
    const file = new URL(path, import.meta.url);
    const inside = file.href.startsWith(root.href);
    for (const { fileName: spec } of ts.preProcessFile(source, true, true).importedFiles) {
      const local = spec.startsWith(".") || spec.startsWith("/");
      const target = new URL(spec, file);
      const allowed = local ? inside === target.href.startsWith(root.href)
        : inside ? ["react", "react-dom"].includes(spec) || (path.includes(".test.") && ["vitest", "@testing-library/react"].includes(spec))
        : !spec.startsWith(manifest.name + "/") || entries.includes(spec.split("?")[0]);
      if (!allowed) violations.push(path + " imports " + spec);
    }
  }
  expect(violations).toEqual([]);
});

// The development server adds code to React modules that fails in a worker, which has no window.
it("keeps React out of the emulator worker", () => {
  const data = "../packages/component-view/src/data.ts";
  const files = new Set(["./worker/emulator.worker.ts"]);
  const modules = new Set<string>();
  for (const path of files) {
    const runtime = ts.transpile(sources[path]!, { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ESNext, jsx: ts.JsxEmit.Preserve });
    for (const { fileName: spec } of ts.preProcessFile(runtime, true, true).importedFiles) {
      if (!spec.startsWith(".")) modules.add(spec);
      const target = spec === manifest.name + "/data" ? new URL(data, import.meta.url) : new URL(spec, new URL(path, import.meta.url));
      const file = Object.keys(sources).find((name) => {
        const { href } = new URL(name, import.meta.url);
        return [target.href, target.href + ".ts", target.href + ".tsx", target.href + "/index.ts"].includes(href);
      });
      if (file) files.add(file);
    }
  }
  expect([...files]).toContain(data);
  expect([...files].filter((path) => path.endsWith(".tsx"))).toEqual([]);
  expect([...modules].filter((name) => name === manifest.name || name.startsWith("react"))).toEqual([]);
});
