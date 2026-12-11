// node --test scripts/publish-update.test.mjs
import assert from "node:assert/strict";
import { test } from "node:test";

import { PUBLIC_BASE, checkReleaseAssets, plannedUploads } from "./publish-update.mjs";

const sha = "a".repeat(64);
const base = `${PUBLIC_BASE}/v0.2.5`;
const entry = (name, extra = {}) => ({ url: `${base}/${name}`, sha256: sha, size: 10, ...extra });
const manifest = (downloads) => ({ version: "0.2.5", downloads });

test("lists public GitHub Release installers for the manifest version", () => {
  const plan = plannedUploads(manifest({
    macos: entry("ClassPing-0.2.5-macOS.dmg"),
    "windows-x64": entry("ClassPing-0.2.5-Windows-x64-Setup.exe"),
  }));
  assert.deepEqual(plan.map((file) => file.name), [
    "ClassPing-0.2.5-macOS.dmg",
    "ClassPing-0.2.5-Windows-x64-Setup.exe",
  ]);
});

test("refuses URLs outside this release, including a different tag", () => {
  for (const url of [
    "https://classping.space/desktop/a.dmg",
    `${PUBLIC_BASE}/v0.2.4/a.dmg`,
    `${PUBLIC_BASE}/v0.2.5.evil/a.dmg`,
  ]) {
    assert.throws(() => plannedUploads(manifest({ macos: entry("a.dmg", { url }) })), /must start with/);
  }
});

test("refuses names that would leave the release folder", () => {
  for (const name of ["../latest.json", "a/b.dmg", ".hidden", "x%2F..%2Fy"]) {
    assert.throws(() => plannedUploads(manifest({ macos: entry(name) })), /unsafe file name/, name);
  }
});

test("refuses missing or malformed release data", () => {
  assert.throws(() => plannedUploads({ downloads: { macos: entry("a.dmg") } }), /release version/);
  assert.throws(() => plannedUploads(manifest({})), /no downloads/);
  assert.throws(() => plannedUploads(manifest({ macos: entry("a.dmg", { sha256: "abc" }) })), /bad sha256/);
  assert.throws(() => plannedUploads(manifest({ macos: entry("a.dmg", { size: 0 }) })), /bad size/);
});

test("requires uploaded GitHub assets with matching URL, size and digest", () => {
  const [file] = plannedUploads(manifest({ macos: entry("a.dmg") }));
  const asset = {
    name: "a.dmg", state: "uploaded", size: 10,
    browser_download_url: file.url, digest: `sha256:${sha}`,
  };
  assert.doesNotThrow(() => checkReleaseAssets([file], [asset]));
  assert.throws(() => checkReleaseAssets([file], [{ ...asset, size: 11 }]), /expected URL and size/);
  assert.throws(() => checkReleaseAssets([file], [{ ...asset, digest: "sha256:bad" }]), /different SHA-256/);
});
