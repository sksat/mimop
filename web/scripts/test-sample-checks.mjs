import test from "node:test";
import assert from "node:assert/strict";
import { missing, checkPaths, checkDefmt } from "./sample-checks.mjs";

test("missing prerequisites warn locally and fail CI", () => {
  const warnings = [];
  missing("install SDK", "", message => warnings.push(message));
  assert.match(warnings[0], /install SDK/);
  assert.throws(() => missing("install SDK", "1"), /install SDK/);
});

test("reject build paths even inside binary data", () => {
  const roots = ["/work/tree", "/home/user", "/cache/cargo"];
  for (const root of roots) {
    assert.throws(() => checkPaths(Buffer.from(`\0${root}/src/lib.rs`), roots), /path/);
  }
  checkPaths(Buffer.from("cargo/src/lib.rs"), roots);
});

test("nRF samples retain RTT and defmt after stripping", () => {
  checkDefmt(Buffer.from("_SEGGER_RTT\0.defmt\0"));
  for (const marker of [".defmt", "_SEGGER_RTT"]) {
    assert.throws(() => checkDefmt(Buffer.from(marker)));
  }
});
