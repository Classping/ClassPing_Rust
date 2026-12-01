#!/usr/bin/env node
// Publish the small signed update manifest for installed ClassPing apps.
// Installers live on this public repository's GitHub Releases. Existing
// apps still check classping.space/desktop for the manifest and signature.
//
//   node scripts/publish-update.mjs <dir>
//
// <dir> holds native-latest.json, its .minisig and the named installers.
// Needs BLOB_READ_WRITE_TOKEN and @vercel/blob@2.7.0. GH_TOKEN is optional
// for the GitHub metadata check, and is supplied by Actions.

import { createHash } from "node:crypto";
import { createReadStream } from "node:fs";
import { readFile } from "node:fs/promises";
import { basename, join } from "node:path";
import { pathToFileURL } from "node:url";

export const PUBLIC_BASE = "https://github.com/Classping/ClassPing_Rust/releases/download";
export const MANIFEST_BASE = "https://classping.space/desktop";
export const BLOB_DIR = "desktop";
export const MANIFEST = "native-latest.json";
export const SIGNATURE = `${MANIFEST}.minisig`;

const SAFE_NAME = /^[A-Za-z0-9][A-Za-z0-9._-]*$/;
const SHA256 = /^[0-9a-f]{64}$/;
const VERSION = /^[0-9]+\.[0-9]+\.[0-9]+$/;

/** Validate the files the signed manifest names, including release tag. */
export function plannedUploads(manifest) {
  const version = manifest?.version;
  if (typeof version !== "string" || !VERSION.test(version)) {
    throw new Error("the manifest has no release version");
  }
  const downloads = manifest?.downloads;
  if (!downloads || typeof downloads !== "object" || Object.keys(downloads).length === 0) {
    throw new Error("the manifest names no downloads");
  }
  const base = `${PUBLIC_BASE}/v${version}`;
  return Object.entries(downloads).map(([platform, entry]) => {
    const { url, sha256, size } = entry ?? {};
    if (typeof url !== "string" || !url.startsWith(`${base}/`)) {
      throw new Error(`${platform}: url must start with ${base}/ (got ${url})`);
    }
    const name = url.slice(base.length + 1);
    if (!SAFE_NAME.test(name)) throw new Error(`${platform}: unsafe file name ${name}`);
    if (typeof sha256 !== "string" || !SHA256.test(sha256)) throw new Error(`${platform}: bad sha256`);
    if (!Number.isInteger(size) || size <= 0) throw new Error(`${platform}: bad size`);
    return { name, url, sha256, size };
  });
}

/** GitHub's asset metadata must match the bytes used to sign the manifest. */
export function checkReleaseAssets(files, assets) {
  for (const file of files) {
    const asset = assets.find((item) => item.name === file.name && item.state === "uploaded");
    if (!asset || asset.size !== file.size || asset.browser_download_url !== file.url) {
      throw new Error(`${file.name} is not an uploaded asset with the expected URL and size`);
    }
    if (asset.digest && asset.digest !== `sha256:${file.sha256}`) {
      throw new Error(`${file.name} on GitHub has a different SHA-256`);
    }
  }
}

async function digest(stream) {
  const hash = createHash("sha256");
  let size = 0;
  for await (const chunk of stream) {
    hash.update(chunk);
    size += chunk.length;
  }
  return { size, sha256: hash.digest("hex") };
}

async function eventually(what, check, tries = 4, waitMs = 5_000) {
  for (let attempt = 1; ; attempt++) {
    try {
      return await check();
    } catch (error) {
      if (attempt >= tries) throw new Error(`${what}: ${error.message}`);
      console.log(`  ${what}: ${error.message}; retrying (${attempt}/${tries - 1})`);
      await new Promise((resolve) => setTimeout(resolve, waitMs));
    }
  }
}

async function verifyGithubRelease(version, files) {
  const url = `https://api.github.com/repos/Classping/ClassPing_Rust/releases/tags/v${version}`;
  const headers = { Accept: "application/vnd.github+json", "User-Agent": "classping-update-publisher" };
  if (process.env.GH_TOKEN) headers.Authorization = `Bearer ${process.env.GH_TOKEN}`;
  const response = await fetch(url, { headers, signal: AbortSignal.timeout(15_000) });
  if (!response.ok) throw new Error(`GitHub release metadata: ${response.status}`);
  const release = await response.json();
  if (release.draft || release.prerelease) throw new Error(`v${version} is not a published stable release`);
  checkReleaseAssets(files, release.assets ?? []);

  // No credentials: prove installed apps can reach the asset URLs.
  for (const file of files) {
    const publicResponse = await fetch(file.url, {
      method: "HEAD", redirect: "follow", signal: AbortSignal.timeout(15_000),
    });
    if (!publicResponse.ok) throw new Error(`${file.name} is not publicly downloadable: ${publicResponse.status}`);
    console.log(`public ${file.url}`);
  }
}

async function publish(dir) {
  const { put } = await import("@vercel/blob");
  const manifestBytes = await readFile(join(dir, MANIFEST));
  const signatureBytes = await readFile(join(dir, SIGNATURE));
  const manifest = JSON.parse(manifestBytes.toString("utf8"));
  const files = plannedUploads(manifest);

  for (const file of files) {
    const local = await digest(createReadStream(join(dir, file.name)));
    if (local.sha256 !== file.sha256 || local.size !== file.size) {
      throw new Error(`${file.name} on disk doesn't match the manifest`);
    }
  }
  await eventually("GitHub release assets", () => verifyGithubRelease(manifest.version, files));

  // Replace the signature first and the manifest last. An app that catches
  // the brief mismatch rejects it and finds the update on its next check.
  for (const [name, bytes] of [[SIGNATURE, signatureBytes], [MANIFEST, manifestBytes]]) {
    const { url } = await put(`${BLOB_DIR}/${name}`, bytes, {
      access: "public",
      addRandomSuffix: false,
      allowOverwrite: true,
      cacheControlMaxAge: 60,
      contentType: name === MANIFEST ? "application/json" : "text/plain",
    });
    console.log(`upload ${url}`);
  }

  await eventually(`check ${MANIFEST_BASE}/${MANIFEST}`, async () => {
    const response = await fetch(`${MANIFEST_BASE}/${MANIFEST}?check=${Date.now()}`, {
      signal: AbortSignal.timeout(15_000),
    });
    if (!response.ok) throw new Error(`${response.status} from classping.space`);
    const live = Buffer.from(await response.arrayBuffer());
    if (!live.equals(manifestBytes)) throw new Error("still serving an older manifest");
  }, 6, 15_000);
  console.log(`live ${MANIFEST_BASE}/${MANIFEST}`);
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  const dir = process.argv[2];
  if (!dir) {
    console.error(`usage: node ${basename(process.argv[1])} <dir>`);
    process.exit(2);
  }
  if (!process.env.BLOB_READ_WRITE_TOKEN) {
    console.error("set BLOB_READ_WRITE_TOKEN");
    process.exit(2);
  }
  publish(dir).catch((error) => {
    console.error(`error: ${error.message}`);
    process.exit(1);
  });
}
