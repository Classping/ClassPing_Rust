#!/usr/bin/env node
// Publish a signed update to the Blob store behind classping.space/desktop.
//
//   node scripts/publish-update.mjs <dir>
//
// <dir> holds native-latest.json, native-latest.json.minisig and every
// installer the manifest names. Needs BLOB_READ_WRITE_TOKEN and
// `npm install --no-save @vercel/blob@2.7.0`.
//
// Why not GitHub Releases: the repo is private, so its download links are a
// 404 for installed apps (they fetch without a GitHub login). classping.space
// rewrites /desktop/* to this Blob store (the web's lib/desktop-release.ts)
// and is already a host the app accepts (crates/sync/src/update.rs).
//
// Order matters, because installed apps act on whatever manifest is live:
//   1. upload the installers,
//   2. download each one back through classping.space and check its hash,
//   3. only then upload the signature and, last, the manifest.
// A failure before step 3 leaves the old manifest in place, so no app is ever
// told about a file that isn't there.

import { createHash } from "node:crypto";
import { createReadStream } from "node:fs";
import { readFile, stat } from "node:fs/promises";
import { basename, join } from "node:path";
import { pathToFileURL } from "node:url";

/** Where installed apps download from; must stay an allowed host in the app. */
export const PUBLIC_BASE = "https://classping.space/desktop";
/** The folder in the Blob store that /desktop/* is rewritten to. */
export const BLOB_DIR = "desktop";
export const MANIFEST = "native-latest.json";
export const SIGNATURE = `${MANIFEST}.minisig`;

const SAFE_NAME = /^[A-Za-z0-9][A-Za-z0-9._-]*$/;
const SHA256 = /^[0-9a-f]{64}$/;

/**
 * The installers a manifest names, checked so a bad manifest can't upload
 * outside the release folder or point apps somewhere unexpected.
 * Pure: takes the parsed manifest, returns [{ name, url, sha256, size }].
 */
export function plannedUploads(manifest, base = PUBLIC_BASE) {
  const downloads = manifest?.downloads;
  if (!downloads || typeof downloads !== "object" || Object.keys(downloads).length === 0) {
    throw new Error("the manifest names no downloads");
  }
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

/** Size and hex SHA-256 of a stream of bytes. */
async function digest(stream) {
  const hash = createHash("sha256");
  let size = 0;
  for await (const chunk of stream) {
    hash.update(chunk);
    size += chunk.length;
  }
  return { size, sha256: hash.digest("hex") };
}

/** Retries `check` a few times: a fresh upload can take a moment to show up. */
async function eventually(what, check, tries = 6, waitMs = 15_000) {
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

async function fetchOk(url) {
  // A query string skips any cached copy of an earlier upload.
  const response = await fetch(`${url}?check=${Date.now()}`, { redirect: "follow" });
  if (!response.ok) throw new Error(`${response.status} from ${url}`);
  return response;
}

async function publish(dir) {
  const { put } = await import("@vercel/blob");
  const manifestBytes = await readFile(join(dir, MANIFEST));
  const signatureBytes = await readFile(join(dir, SIGNATURE));
  const uploads = plannedUploads(JSON.parse(manifestBytes.toString("utf8")));

  // The manifest must describe the files beside it, byte for byte.
  for (const file of uploads) {
    const local = await digest(createReadStream(join(dir, file.name)));
    if (local.sha256 !== file.sha256 || local.size !== file.size) {
      throw new Error(`${file.name} on disk doesn't match the manifest`);
    }
  }

  for (const file of uploads) {
    const { size } = await stat(join(dir, file.name));
    console.log(`upload ${file.name} (${size} bytes)`);
    await put(`${BLOB_DIR}/${file.name}`, createReadStream(join(dir, file.name)), {
      access: "public",
      addRandomSuffix: false,
      allowOverwrite: true, // a rerun uploads the same bytes again
      multipart: true, // installers are tens of MB
      contentType: "application/octet-stream",
    });
  }

  for (const file of uploads) {
    await eventually(`check ${file.url}`, async () => {
      const response = await fetchOk(file.url);
      const remote = await digest(response.body);
      if (remote.sha256 !== file.sha256 || remote.size !== file.size) {
        throw new Error("served bytes don't match the manifest");
      }
    });
    console.log(`ok ${file.url}`);
  }

  // Two uploads can't be atomic: for up to a minute an app may see the new
  // signature with the old manifest. It refuses that pair and finds the
  // update on its next check. (This file is not inside shell quotes, so
  // apostrophes here are fine.)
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

  await eventually(`check ${PUBLIC_BASE}/${MANIFEST}`, async () => {
    const live = Buffer.from(await (await fetchOk(`${PUBLIC_BASE}/${MANIFEST}`)).arrayBuffer());
    if (!live.equals(manifestBytes)) throw new Error("still serving an older manifest");
  });
  console.log(`live ${PUBLIC_BASE}/${MANIFEST}`);
}

// Run only when called as a script, so the tests can import plannedUploads.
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
