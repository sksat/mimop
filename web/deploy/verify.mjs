// Checks that the site serves every file of a build: node verify.mjs DIST URL
// Cloudflare can answer 500 for a new file for minutes after the deployment that uploaded it.
import { readdir, readFile } from "node:fs/promises";
import { relative, sep } from "node:path";

const [dist, site] = process.argv.slice(2);
const GIVE_UP = Date.now() + 15 * 60_000;

/** Why the site does not serve a file, or undefined if it does. */
async function problem(path) {
  try {
    const response = await fetch(new URL(path, site), { signal: AbortSignal.timeout(60_000) });
    const body = Buffer.from(await response.arrayBuffer());
    if (!response.ok) return `HTTP ${response.status}`;
    // Cloudflare adds its analytics script to pages.
    if (!path.endsWith(".html") && !body.equals(await readFile(`${dist}/${path}`))) return "different content";
  } catch (error) {
    return String(error);
  }
}

const entries = await readdir(dist, { recursive: true, withFileTypes: true });
let missing = entries
  .filter(entry => entry.isFile() && entry.name !== "_headers")
  .map(entry => relative(dist, `${entry.parentPath}/${entry.name}`).replaceAll(sep, "/"));
console.log(`${missing.length} files`);
for (;;) {
  const queue = missing;
  const failed = [];
  await Promise.all(Array.from({ length: 8 }, async () => {
    for (let path; (path = queue.pop()); ) {
      const reason = await problem(path);
      if (reason) failed.push([path, reason]);
    }
  }));
  if (!failed.length) break;
  for (const [path, reason] of failed) console.log(`${path}: ${reason}`);
  if (Date.now() > GIVE_UP) {
    console.log("::error::The site does not serve all files of this build.");
    process.exit(1);
  }
  missing = failed.map(([path]) => path);
  await new Promise(resolve => setTimeout(resolve, 10_000));
}
console.log("The site serves this build.");
