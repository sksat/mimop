// Writes _headers of a site build: deploy/_headers, plus the policy of /docs/. Starlight
// puts small scripts into its pages, and the policy allows exactly those of this build.
import { createHash } from "node:crypto";
import { globSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";

const site = path.resolve(process.argv[2]);
const common = readFileSync(new URL("_headers", import.meta.url), "utf8");
const policy = /^ {2}(Content-Security-Policy: .*)$/m.exec(common)[1];

const hashes = new Set();
for (const file of globSync("docs/**/*.html", { cwd: site })) {
  const html = readFileSync(path.join(site, file), "utf8");
  for (const [, attributes, script] of html.matchAll(/<script\b([^>]*)>([\s\S]*?)<\/script>/g)) {
    if (/\ssrc=/.test(attributes) || !script) continue;
    hashes.add(`'sha256-${createHash("sha256").update(script).digest("base64")}'`);
  }
}
if (hashes.size === 0) throw new Error(`${site}/docs has no pages`);

const docs = policy
  .replace(/script-src [^;]*/, `script-src 'self' 'wasm-unsafe-eval' ${[...hashes].sort().join(" ")} https://static.cloudflareinsights.com/beacon.min.js/`);
writeFileSync(
  path.join(site, "_headers"),
  `${common.trimEnd()}\n\n/docs/*\n  ! Content-Security-Policy\n  ${docs}\n\n/docs/_astro/*\n  Cache-Control: public, max-age=31536000, immutable\n\n/docs/*.md\n  Content-Type: text/markdown; charset=utf-8\n\n/docs/*.txt\n  Content-Type: text/plain; charset=utf-8\n\n/llms.txt\n  Content-Type: text/plain; charset=utf-8\n`,
);
