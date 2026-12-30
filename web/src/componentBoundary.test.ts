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

it("keeps workbench helpers out of the published API", async () => {
  const api = await import("../packages/component-view/src/index");
  expect(Object.keys(api).sort()).toEqual([
    "Board", "BoardPicture", "Display", "Joystick", "Led", "PushButton", "boards", "headerPins", "pinLabel",
  ]);
});
