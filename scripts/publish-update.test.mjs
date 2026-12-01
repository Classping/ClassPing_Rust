// node --test scripts/publish-update.test.mjs
import assert from "node:assert/strict";
import { test } from "node:test";

import { PUBLIC_BASE, plannedUploads } from "./publish-update.mjs";

const sha = "a".repeat(64);
const entry = (name, extra = {}) => ({ url: `${PUBLIC_BASE}/${name}`, sha256: sha, size: 10, ...extra });

test("lists each installer under classping.space/desktop", () => {
  const plan = plannedUploads({
    downloads: {
      macos: entry("ClassPing-0.2.5-macOS.dmg"),
      "windows-x64": entry("ClassPing-0.2.5-Windows-x64-Setup.exe"),
    },
  });
  assert.deepEqual(
    plan.map((file) => file.name),
    ["ClassPing-0.2.5-macOS.dmg", "ClassPing-0.2.5-Windows-x64-Setup.exe"],
  );
});

test("refuses GitHub links, which a private repo serves as 404", () => {
  assert.throws(
    () =>
      plannedUploads({
        downloads: { macos: { url: "https://github.com/a/b/releases/download/v1/x.dmg", sha256: sha, size: 1 } },
      }),
    /must start with/,
  );
});

test("refuses names that would leave the release folder", () => {
  for (const name of ["../latest.json", "a/b.dmg", ".hidden", "x%2F..%2Fy"]) {
    assert.throws(() => plannedUploads({ downloads: { macos: entry(name) } }), /unsafe file name/, name);
  }
});

test("refuses an entry without a real hash or size", () => {
  assert.throws(() => plannedUploads({ downloads: { macos: entry("a.dmg", { sha256: "abc" }) } }), /bad sha256/);
  assert.throws(() => plannedUploads({ downloads: { macos: entry("a.dmg", { size: 0 }) } }), /bad size/);
});

test("refuses a manifest with no downloads", () => {
  assert.throws(() => plannedUploads({}), /no downloads/);
  assert.throws(() => plannedUploads({ downloads: {} }), /no downloads/);
});
