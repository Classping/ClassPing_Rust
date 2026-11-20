---
title: " Dashboard.md: things only Kelvin can do"
date: 2026-11-19
generated_by: skills-for-architects
---

# Dashboard.md: things only Kelvin can do

Steps that need a dashboard login, a payment or a secret, so no agent can do
them. Work top to bottom; each says why it matters and how to check it worked.
Agents: add to this file whenever you hit one of these, never guess a secret.

Status key: ☐ to do · ☑ done · ⏭ skipped for now

---

## 1. ☑ Let Claude into your Vercel team (2 minutes)

**Why:** Claude's Vercel connection can't see the `kelvinmusiomi99-5155s-projects`
team, so it can't check env vars, Blob stores or deploy logs for you.

1. In Claude, ask: "authorize Vercel team access". It replies with a one-time
   link (valid 10 minutes).
2. Open it while signed in to Vercel, review, **Approve**.

**Check:** ask Claude to list your Vercel projects; ClassPing should appear.

---

## 2. ☐ Turn on the old desktop app's update channel (`/desktop/latest.json`)

> **2026-11-19:** still open. `https://classping.space/desktop/latest.json`
> returns 404, so the check below has not passed yet. If steps 1–5 are done,
> step 6 (publish `desktop-v2.1.0`) is what is left.

**Why:** `https://classping.space/desktop/latest.json` returns 404 because the
Tauri app's release pipeline was never set up: the file store and two settings
don't exist yet. Installed Tauri apps silently retry, so nothing is broken for
users, but they can never receive an update (for example, one telling them to
move to the new native app). The signing keys already exist as GitHub secrets.

1. **Create the store:** Vercel → your team → **Storage** → **Create** →
   **Blob** → name it `classping-desktop` → access **Public** → Create.
2. **Connect it:** in the store, **Connect Project** → `ClassPing` → all
   environments. Vercel adds `BLOB_READ_WRITE_TOKEN` to the project.
3. **Copy the token to GitHub:** store → **.env.local** tab → copy the
   `BLOB_READ_WRITE_TOKEN` value. Then GitHub → `perzival-22/ClassPing` →
   Settings → Secrets and variables → Actions → **New repository secret** →
   name `BLOB_READ_WRITE_TOKEN`, paste.
4. **Point the site at it:** the store's page shows its base URL, like
   `https://abc123xyz.public.blob.vercel-storage.com`. Vercel → ClassPing →
   Settings → Environment Variables → add `DESKTOP_RELEASES_ORIGIN` = that URL
   (no trailing slash), environment **Production** → Save.
5. **Redeploy:** Vercel → ClassPing → Deployments → latest → ⋯ → **Redeploy**.
6. **Publish the first manifest:** tell Claude "publish desktop-v2.1.0". It
   pushes the `desktop-v2.1.0` tag (matching `src-tauri/tauri.conf.json`) and
   the existing `desktop-release` workflow builds, signs and uploads
   `latest.json`.

**Check:** `https://classping.space/desktop/latest.json` shows JSON with
`"version": "2.1.0"`.

---

## 3. ⏭ Skipped for now · Mac: remove the "unidentified developer" warning (Apple, $99/year)

**Why:** the Mac app is only ad-hoc signed, so macOS blocks the first launch
until the student right-clicks → Open. Notarisation removes that. This Mac only
has an *Apple Development* certificate, which can't be used for this.

1. Join the **Apple Developer Program**: developer.apple.com/programs → Enroll.
2. Make a **Developer ID Application** certificate: Xcode → Settings →
   Accounts → your team → Manage Certificates → **+** → Developer ID
   Application.
3. Export it: Keychain Access → My Certificates → right-click the
   "Developer ID Application: …" entry → Export → `.p12` with a password.
   Base64 it: `base64 -i cert.p12 | pbcopy`.
4. Make an **App Store Connect API key** for notarising:
   appstoreconnect.apple.com → Users and Access → Integrations → Keys → **+**
   → role Developer → download the `.p8` (only downloadable once). Note the
   **Key ID** and **Issuer ID**.
5. GitHub → `perzival-22/ClassPing_Rust` → Settings → Secrets → Actions, add:
   - `MACOS_CERT_P12_BASE64`: the base64 from step 3
   - `MACOS_CERT_PASSWORD`: the .p12 password
   - `APPLE_API_KEY_ID`, `APPLE_API_ISSUER_ID`: from step 4
   - `APPLE_API_KEY_P8`: the whole contents of the `.p8` file

**Check:** the next `v*` release's Mac job log says "notarization: Accepted",
and the `.dmg` opens on another Mac without the warning. (The release workflow
signs and notarises automatically once these secrets exist; until then it
ad-hoc signs as now.)

---

## 4. ⏭ Skipped for now · Windows: remove the SmartScreen warning (optional, paid)

**Why:** unsigned installers show "Windows protected your PC". The cheapest
route is **Azure Trusted Signing** (about $10/month; requires identity checks
for an individual developer).

1. Azure portal → create a **Trusted Signing account** → **Identity
   validation** (individual) → wait for approval → create a **Certificate
   profile** (Public Trust).
2. Create an **App registration** (Entra ID) and give it the *Trusted Signing
   Certificate Profile Signer* role on the account.
3. GitHub → `ClassPing_Rust` → Secrets → Actions, add `AZURE_TENANT_ID`,
   `AZURE_CLIENT_ID`, `AZURE_CLIENT_SECRET`, `AZURE_TRUSTED_SIGNING_ENDPOINT`,
   `AZURE_TRUSTED_SIGNING_ACCOUNT`, `AZURE_TRUSTED_SIGNING_PROFILE`.

**Check:** right-click the installer → Properties → Digital Signatures shows
your name.

---

## 5. ☑ Clerk: allow the native app's sign-in return link

**Why:** desktop sign-in opens the browser and comes back to the app through a
link (decision W-2). The native app uses its own scheme, `classping-native://`,
so it doesn't fight the Tauri app over `classping://`.

1. Clerk dashboard → ClassPing (production instance) → **Native applications**
   (or Configure → Paths/Redirects, depending on the dashboard version) →
   **Allowlist for mobile SSO redirect** → add `classping-native://auth`.
2. Nothing to copy back: the app uses the same publishable key as the web.

**Check:** in the native app, Account → Sign in opens the browser and returns
signed in.

---

## 7. ☐ Updates: make the release signing key (phase 4d)

**Why:** the native app only installs updates whose manifest is signed by
*your* key. The public half is built into every copy, so losing the secret
half means installed apps can never be updated again. Keep a backup.

1. In the repo, pick a long password and run:
   `CLASSPING_UPDATE_KEY_PASSWORD='…' cargo run -p update-sign -- keygen ~/ClassPing-update-key`
   It writes `classping-update.key` (secret, encrypted) and
   `classping-update.pub`, and prints the public key line.
2. Back up that folder and the password somewhere safe (a password manager).
   Never commit it.
3. GitHub → `perzival-22/ClassPing_Rust` → Settings → Secrets and variables →
   Actions:
   - **Secrets:** `CLASSPING_UPDATE_SECRET_KEY` = the whole text of
     `classping-update.key`; `CLASSPING_UPDATE_KEY_PASSWORD` = the password;
     `BLOB_READ_WRITE_TOKEN` = the same token as §2 step 3.
   - **Variables:** `CLASSPING_UPDATE_PUBLIC_KEY` = the printed public key line.
4. Needs §2 (the Blob store and the `/desktop` rewrite) for the manifest to be
   reachable at `classping.space/desktop/native-latest.json`.

**Check:** after the next `v*` release, that URL shows JSON with the new
version, and an older installed copy's About screen offers the update.

---

## 6. ☐ After you approve items above, tell Claude

Say "Dashboard items N done" and it will verify each one and continue the work
that was waiting on it (see `docs/PHASES.md` → "Blocked on Dashboard").
