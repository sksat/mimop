// The pages carry scripts and styles of these packages, whose licenses ask for the notice.
import { readFileSync, writeFileSync } from "node:fs";
import path from "node:path";

const PACKAGES = [
  "@astrojs/starlight",
  "astro",
  "@expressive-code/core",
  "@expressive-code/plugin-frames",
  "pagefind",
];

const notices = PACKAGES.map((name) => {
  const folder = new URL(`node_modules/${name}/`, import.meta.url);
  const { version, license } = JSON.parse(readFileSync(new URL("package.json", folder), "utf8"));
  if (license !== "MIT") throw new Error(`${name} is now under ${license}`);
  return `${name} ${version} (${license})\n\n${readFileSync(new URL(name === "pagefind" ? "LICENSE/LICENSE" : "LICENSE", folder), "utf8").trim()}\n`;
});
writeFileSync(path.join(process.argv[2], "THIRD-PARTY-LICENSES.txt"), notices.join(`\n${"-".repeat(72)}\n\n`));
