// The pages carry scripts and styles of these packages, whose licenses ask for the notice.
import { globSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";

const PACKAGES = {
  "@astrojs/starlight": ["LICENSE"],
  astro: ["LICENSE"],
  "@expressive-code/core": ["LICENSE"],
  "@expressive-code/plugin-frames": ["LICENSE"],
  pagefind: ["LICENSE/LICENSE", "LICENSE/LICENSE-vscode-ripgrep"],
};

const notices = Object.entries(PACKAGES).map(([name, files]) => {
  const folder = new URL(`node_modules/${name}/`, import.meta.url);
  const { version, license } = JSON.parse(readFileSync(new URL("package.json", folder), "utf8"));
  if (license !== "MIT") throw new Error(`${name} is now under ${license}`);
  const text = files.map((file) => readFileSync(new URL(file, folder), "utf8").trim()).join("\n\n");
  return `${name} ${version} (${license})\n\n${text}\n`;
});
writeFileSync(path.join(process.argv[2], "THIRD-PARTY-LICENSES.txt"), notices.join(`\n${"-".repeat(72)}\n\n`));

// Pagefind also writes its own screens, which Starlight does not load.
const search = path.join(process.argv[2], "pagefind");
for (const file of globSync("pagefind-{highlight,ui,modular-ui,component-ui}.*", { cwd: search })) {
  rmSync(path.join(search, file));
}
