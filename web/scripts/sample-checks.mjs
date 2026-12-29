export function missing(reason, ci = process.env.CI, warn = console.warn) {
  if (ci) throw Error(reason);
  warn(`Skipping ${reason}`);
}

export function checkPaths(bytes, roots) {
  for (const root of roots) {
    if (bytes.includes(root + "/")) throw Error(`embedded build path under ${root}`);
  }
}
