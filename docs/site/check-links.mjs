// Every link between the built pages must lead to a page or file, and to a heading that exists.
import { existsSync, globSync, readFileSync, statSync } from "node:fs";
import path from "node:path";

const root = path.resolve(process.argv[2]);
const pages = new Map(globSync("docs/**/*.html", { cwd: root }).map((file) => [file, readFileSync(path.join(root, file), "utf8")]));
const ids = new Map([...pages].map(([file, html]) => [file, new Set([...html.matchAll(/\sid="([^"]+)"/g)].map((m) => m[1]))]));
const broken = new Set();

for (const [file, html] of pages) {
  if (file === "docs/404.html") continue;
  const from = `https://mimop.dev/${file.replace(/index\.html$/, "")}`;
  for (const [, url] of html.matchAll(/<(?:a|img|script|link|source)\b[^>]*?\s(?:href|src|srcset)="([^"]+)"/g)) {
    const to = new URL(url.replaceAll("&amp;", "&"), from);
    if (to.origin !== "https://mimop.dev" || !to.pathname.startsWith("/docs")) continue;
    let goal = path.join(root, decodeURIComponent(to.pathname));
    if (existsSync(goal) && statSync(goal).isDirectory()) goal = path.join(goal, "index.html");
    const hash = decodeURIComponent(to.hash.slice(1));
    if (!existsSync(goal)) broken.add(`${file}: ${url}`);
    else if (hash && !ids.get(path.relative(root, goal))?.has(hash)) broken.add(`${file}: ${url} has no such heading`);
  }
}
// Headings of the Markdown pages are those of the HTML page beside them.
const sources = globSync("docs/**/*.{md,txt}", { cwd: root });
for (const file of sources) {
  for (const [, url] of readFileSync(path.join(root, file), "utf8").matchAll(/(https:\/\/mimop\.dev\/docs\/[^\s)>"`]*)/g)) {
    const to = new URL(url);
    const goal = path.join(root, decodeURIComponent(to.pathname));
    const html = to.pathname.slice(1).replace(/(index)?\.md$/, (_, home) => (home ? "index.html" : "/index.html"));
    if (!existsSync(goal)) broken.add(`${file}: ${url}`);
    else if (to.hash && !ids.get(html)?.has(decodeURIComponent(to.hash.slice(1)))) broken.add(`${file}: ${url} has no such heading`);
  }
}
for (const file of sources) {
  const other = /\]\((?!https?:|#)[^)]*\)/.exec(readFileSync(path.join(root, file), "utf8").replace(/^(`{3,})[\s\S]*?^\1$/gm, ""));
  if (other) broken.add(`${file}: ${other[0]} is relative`);
}
if (pages.size === 0) broken.add(`no pages in ${root}`);
for (const line of broken) console.error(line);
console.log(`${pages.size} pages, ${sources.length} Markdown and text files, ${broken.size} broken links`);
process.exitCode = broken.size ? 1 : 0;
