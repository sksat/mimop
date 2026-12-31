import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const web = fileURLToPath(new URL("../", import.meta.url));
const source = join(web, "packages/component-view");
const project = mkdtempSync(join(tmpdir(), "mimop-consumer-"));
const name = "@sksat/mimop-component-view";
const read = path => readFileSync(path, "utf8");
const write = (path, text) => writeFileSync(join(project, path), text);
const run = (command, args, cwd = project) => execFileSync(command, args, { cwd, stdio: "inherit" });

try {
  run("pnpm", ["pack", "--pack-destination", project], source);
  const archive = readdirSync(project).find(file => file.endsWith(".tgz"));
  assert.ok(archive);

  // Reuse the exact packages installed from the workspace lockfile, even on a cold CI cache.
  const dependencies = { [name]: "file:./" + archive };
  for (const dep of ["react", "react-dom", "@types/react", "@types/react-dom", "typescript", "vite"]) {
    dependencies[dep] = "link:" + realpathSync(join(web, "node_modules", dep));
  }
  write("package.json", JSON.stringify({ private: true, type: "module", dependencies }));
  run("pnpm", ["install", "--offline", "--no-frozen-lockfile", "--ignore-scripts", "--store-dir", ".store", "--config.auto-install-peers=false"]);

  const installed = join(project, "node_modules", name);
  const pkg = JSON.parse(read(join(installed, "package.json")));
  assert.equal(pkg.name, name);
  assert.deepEqual(Object.keys(pkg.exports), [".", "./component-view.css"]);
  assert.equal(pkg.exports["."].types, "./dist/index.d.ts");
  assert.equal(pkg.exports["."].import, "./dist/index.js");
  assert.deepEqual(pkg.exports["./component-view.css"], { types: "./dist/component-view.css.d.ts", default: "./dist/component-view.css" });
  assert.equal(pkg.license, "MPL-2.0");
  assert.equal(pkg.publishConfig.access, "public");
  assert.equal(read(join(installed, "LICENSE")), read(join(web, "../LICENSE")));
  assert.match(read(join(installed, "NOTICE.md")), /CC0 1.0/);
  const readme = read(join(installed, "README.md"));
  assert.match(readme, /twisst\/Pico-pinout-posters/);
  const examples = [...readme.matchAll(/```tsx\n([\s\S]*?)```/g)];
  assert.ok(examples.length > 0);
  examples.forEach(([, code], i) => write(`example${i}.tsx`, code));
  write("index.html", '<div id="root"></div><script type="module" src="/main.tsx"></script>');
  write("main.tsx", `
    import { createRoot } from "react-dom/client";
    ${examples.map((_, i) => `import Example${i} from "./example${i}.js";`).join("\n")}
    createRoot(document.getElementById("root")!).render(<>${examples.map((_, i) => `<Example${i} />`).join("")}</>);
  `);
  write("tsconfig.json", JSON.stringify({ compilerOptions: {
    target: "ES2022", module: "ESNext", moduleResolution: "Bundler", jsx: "react-jsx", strict: true, noEmit: true,
  } }));
  write("ssr.mjs", `
    import assert from "node:assert/strict";
    import { createElement } from "react";
    import { renderToStaticMarkup } from "react-dom/server";
    import { Board, BoardPicture, boards } from "${name}";
    assert.ok(boards.length > 0);
    for (const { id } of boards) {
      assert.match(renderToStaticMarkup(createElement(Board, { id })), /<svg/);
      assert.match(renderToStaticMarkup(createElement(BoardPicture, { id })), /src="data:image/);
    }
  `);
  run("node", ["ssr.mjs"]);
  run("node", ["node_modules/typescript/bin/tsc"]);
  run("node", ["node_modules/typescript/bin/tsc", "--module", "NodeNext", "--moduleResolution", "NodeNext"]);
  run("node", ["node_modules/vite/bin/vite.js", "build"]);
  assert.ok(readdirSync(join(project, "dist/assets")).some(file => file.endsWith(".css")));
} finally {
  rmSync(project, { recursive: true, force: true });
}
