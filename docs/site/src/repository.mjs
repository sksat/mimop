// The pages are the README and docs/**/*.md, unchanged. GitHub shows the same files, so
// they have no front matter and their links are relative to the repository.
import { readFileSync } from "node:fs";
import path from "node:path";
import { glob } from "astro/loaders";

// npm runs the build in docs/site. The bundle moves this module, so its own address does not help.
const ROOT = `${path.resolve("../..")}/`;
const SITE = "https://mimop.dev";
const BASE = "/docs/";
const BLOB = "https://github.com/sksat/mimop/blob/main/";
const RAW = "https://raw.githubusercontent.com/sksat/mimop/main/";
const HOME = { "README.md": "index", "README.ja.md": "ja" };
const NOT_FOR_USERS = new Set(["docs/RELEASING.md"]);

/** The page of a file, or undefined for a file that only GitHub shows. */
function page(file) {
  if (file in HOME) return HOME[file];
  const name = /^docs\/((?:mcu\/|boards\/)?[^/]+)\.md$/.exec(file)?.[1];
  return NOT_FOR_USERS.has(file) ? undefined : name;
}

export function repositoryDocs() {
  const files = glob({
    base: ROOT,
    pattern: [...Object.keys(HOME), "docs/*.md", "docs/{mcu,boards}/*.md", ...[...NOT_FOR_USERS].map((file) => `!${file}`)],
    generateId: ({ entry }) => page(entry),
  });
  return {
    ...files,
    load: (context) =>
      files.load({
        ...context,
        parseData: (entry) => context.parseData({ ...entry, data: { title: title(entry), ...entry.data } }),
      }),
  };
}

function title({ id, filePath }) {
  if (id === "index" || id === "ja") return "mimop";
  const heading = /^# (.+)$/m.exec(readFileSync(filePath, "utf8"));
  if (!heading) throw new Error(`${filePath} has no title`);
  return heading[1];
}

/** Where a link of `file` leads on the site. Other files of the repository are on GitHub. */
export function target(file, url) {
  let address = url;
  if (address.startsWith(RAW)) address = `/${address.slice(RAW.length)}`;
  else if (address.startsWith(BLOB)) address = `/${address.slice(BLOB.length)}`;
  if (/^([a-z]+:|#)/.test(address)) return url;
  const [pathname, hash = ""] = address.split(/(?=#)/);
  const inside = path.posix.normalize(
    pathname.startsWith("/") ? pathname.slice(1) : path.posix.join(path.posix.dirname(file), pathname),
  );
  if (inside.startsWith("assets/")) return BASE + inside;
  const id = page(inside);
  if (id === undefined) return BLOB + inside + hash;
  const language = file === "README.ja.md" && id !== "ja" ? "ja/" : "";
  return BASE + (language + id).replace(/(^|\/)index$/, "$1").replace(/([^/])$/, "$1/") + hash;
}

/** The logo, the badges and the language switch of a README. The site has its own. */
function decoration(node) {
  if (node.type === "html") return true;
  if (node.type !== "paragraph") return false;
  const links = node.children.filter((child) => child.type === "link");
  return links.length > 0 && links.every((link) => link.children[0]?.type === "image" || /(^|\/)README(\.ja)?\.md$/.test(link.url));
}

/** Where the Markdown of a page is: /docs/testing.md for /docs/testing/. Starlight calls the first page "". */
export const markdownPath = (id) => `${BASE}${id || "index"}.md`;

/** The source of a page for programs: as in the repository, with links that work outside it. */
export function markdown({ filePath, body }) {
  const file = path.relative(ROOT, path.resolve(filePath)).split(path.sep).join("/");
  const absolute = (url) => {
    const to = target(file, url);
    if (!to.startsWith("/")) return to;
    const [pathname, hash = ""] = to.split(/(?=#)/);
    // Only the README has a translation.
    const id = pathname.slice(BASE.length).replace(/\/$/, "").replace(/^ja\//, "");
    return SITE + (pathname.endsWith("/") ? markdownPath(id) : pathname) + hash;
  };
  const text = file in HOME ? body.replace(/^[\s\S]*?\n(?=mimop )/, "# mimop\n\n") : body;
  return text
    .replace(/^<!-- .* -->\n/gm, "")
    .split(/^(`{3,}[\s\S]*?^`{3,}$)/m)
    .map((part, index) =>
      index % 2
        ? part
        : part
            .replace(/\]\(([^)\s]+)\)/g, (_, url) => `](${absolute(url)})`)
            .replace(/^(\[[^\]]+\]: )(\S+)$/gm, (_, label, url) => label + absolute(url))
            .replace(/\b(src|srcset|href)="([^"]+)"/g, (_, name, url) => `${name}="${absolute(url)}"`),
    )
    .join("");
}

export function repositoryLinks() {
  return (tree, { path: filePath }) => {
    const file = path.relative(ROOT, filePath).split(path.sep).join("/");
    if (file in HOME) {
      tree.children.splice(0, tree.children.findIndex((node) => !decoration(node)));
    } else if (tree.children[0]?.type === "heading") {
      tree.children.shift();
    }
    const visit = (node) => {
      if (["link", "image", "definition"].includes(node.type)) node.url = target(file, node.url);
      if (node.type === "html") {
        node.value = node.value.replace(
          /\b(src|srcset|href)="([^"]+)"/g,
          (_, name, url) => `${name}="${target(file, url)}"`,
        );
      }
      node.children?.forEach(visit);
    };
    visit(tree);
  };
}
