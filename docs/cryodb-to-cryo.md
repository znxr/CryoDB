# CryoDB → Cryo 1.0.0

How people running CryoDB 0.4.0 or 0.5.0 end up on Cryo without losing anything.
Everything below was built and tested in a private repository first, with a
throwaway key. Nothing was published to github.com/znxr/cryodb until the owner
said so.

The honest goal: every migration that starts either finishes with the data
checked, or leaves a CryoDB that still opens and data that is intact.

## What is already true

- 0.4.0 and 0.5.0 ship the same updater (`src/update/mod.rs` is identical).
- **Where old clients look.** Every installed CryoDB reads
  `https://cryodb.znxr.dev/latest.json`. Caddy on the site's server, behind
  Cloudflare, answers with a 302 to
  `https://github.com/znxr/cryodb/releases/latest/download/latest.json`. As things
  stand, the release marked **Latest** in znxr/cryodb is what every user's
  CryoDB reads.
- **The manifest format.**
  - It is signed with ed25519 over
    `cryosql-update-v1\nversion=…\nprotocol=…\npub_date=…\n` plus one
    `kind\turl\tsha256\tsize` line per artifact, sorted by kind.
  - Old clients use only their own key: `linux-x64-appimage`, `windows-x64` or
    `macos-arm64`.
  - A manifest without their key reads as "up to date".
  - `protocol` must be 1, or old clients refuse the manifest.
- **The old updater needs a click.** It installs in place, relaunches without a
  health check and keeps nothing behind:
  - Linux writes `.cryodb-update.AppImage` next to the old file, renames it over
    the AppImage and relaunches it.
  - Windows extracts `cryodb.exe` with PowerShell and swaps the running exe. A
    helper then deletes `cryodb-previous.exe`.
  - macOS extracts `CryoDB.app`, swaps the bundle, deletes the backup and relinks
    `/usr/local/bin/cryodb`.
  Whatever an old client downloads must therefore be a working CryoDB.
- `pacman` and `dpkg` installs are notify-only. No such packages were ever
  published.
- **Where the data lives.** CryoDB takes the first match of `CRYODB_CONFIG`,
  `CRYODB_CONFIG_DIR`, `$XDG_CONFIG_HOME/cryodb`, `~/.config/cryodb`, and the
  system temp folder (it also renames an old `cryosql` folder). Windows does not
  set `HOME`, so its data usually sits in `%TEMP%\cryodb`, which Disk Cleanup
  can empty. Cryo's importer checks all of these.
- **Passwords and keys.**
  - CryoDB 0.4.0 and 0.5.0 build `keyring` without a platform backend, so the
    keychain copy only lived in memory.
  - The connection password and the AI key are also written in plain text to
    `favorites.toml` and `settings.toml`.
  - Cryo's importer reads them and stores them in the system keychain.

## The pieces

### Two feeds

- **Legacy feed** (`latest.json`, read by CryoDB 0.4/0.5):
  - version `0.6.0`, protocol 1;
  - its three old keys point at the bridge.
- **Cryo feed** (`cryo.json`, read by the bridge and by Cryo):
  - served at `https://cryo.znxr.dev/cryo.json`, falling back to
    `https://cryodb.znxr.dev/cryo.json`;
  - Cryo's own version;
  - keys `cryo-linux-x64`, `cryo-windows-x64`, `cryo-macos-arm64`.

Both feeds are signed with the CryoDB release key (`CRYODB_UPDATE_KEY`), which only
the release job reads. They are independent: a Cryo release never changes what
CryoDB users are offered.

The legacy redirect points at fixed release URLs instead of `releases/latest`.
It is switched in the server's Caddyfile:
1. Back the file up.
2. Run `caddy validate`.
3. Run `systemctl reload caddy`. Never a restart: the server also runs nolby.

The stages:

| Stage | `cryodb.znxr.dev/latest.json` redirects to | What CryoDB users see |
|---|---|---|
| Before publishing Cryo | `…/releases/download/v0.5.0/latest.json` | 0.5.0 users: nothing. 0.4.0 users: the usual 0.5.0 update |
| Offer the move | `…/releases/download/v0.6.0/latest.json` | "CryoDB 0.6.0 is available" |
| Stop | back to the v0.5.0 URL | No new offers |

When stopped:
- An offer already on someone's screen still installs the bridge. That is
  harmless, because the bridge is CryoDB.
- Bridges already installed keep reading `cryo.json`.

### The bridge (CryoDB 0.6.0)

This is CryoDB 0.5.0 from the `v0.5.0` tag plus a small patch kept in this repo
(`packaging/bridge/`). It is built in the three shapes the old updater expects and
published once, as release v0.6.0. It is a complete CryoDB: if Cryo does not suit
someone, they still have the app they had.

**The first hop** (old updater installs the bridge) is the same mechanism every
past CryoDB update used. It is the one step that is not ours to change.

Failures the old code cannot avoid:

| Case | What happens | What CryoDB users get |
|---|---|---|
| A folder with an apostrophe on Windows | PowerShell fails before anything is replaced | CryoDB stays as it was |
| A folder that can't be written to | The update fails before any rename | CryoDB stays as it was |
| A crash between the two renames | The old app is gone | Recovery link to the v0.5.0 downloads and the Cryo installers, kept on the release page and the site |

What the patch adds:

1. **First launch after the update.**
   - It shows: "CryoDB continues as Cryo. Install Cryo?"
   - It downloads the artifact from `cryo.json` and checks it against the
     signature.
   - It installs Cryo next to CryoDB, then opens it.
   - It writes `bridge.json` with its own path and bundle id into CryoDB's
     folder.
2. **Install next to CryoDB, per system.**
   - Linux: `Cryo-x86_64.AppImage` in the same folder, or `~/Applications` if that
     one can't be written to, plus a desktop entry and icon.
   - macOS: `Cryo.app` next to `CryoDB.app`, or `~/Applications` if `/Applications`
     can't be written to. It is downloaded by the app, so it carries no
     quarantine flag. The bundle is ad-hoc signed by the build.
   - Windows: runs the Cryo setup, which the user sees with its "add cryo to PATH"
     option. The bridge waits for the setup and reports whether it finished or
     was cancelled.
3. **Failure handling.** Each step writes to unique temporary names. If anything
   fails, CryoDB keeps running unchanged and shows the error plus a link to
   download Cryo by hand.
4. **Its own update check.** From then on, the updater banner only offers "Open
   Cryo" or "Install Cryo". The bridge never replaces itself again.

### Cryo

- **First run.**
  - Before importing, Cryo copies CryoDB's folder into its own data folder. This
    keeps the data safe from Disk Cleanup on Windows.
  - It then imports:
    - connections with their passwords, saved queries, AI settings and history
      (done);
    - folders, diagrams, `config.toml` and the CLI history (to do).
  - The import never writes into CryoDB's folder; a test covers this.
  - The user can point at another folder if CryoDB used a custom one.
  - The import reports what it skipped, such as history beyond the cap or
    entries for unknown connections. Running it again is safe.
- **Removing CryoDB.**
  - Offered in Settings only after the user confirms their connections work.
  - Before acting, Cryo checks that the path in `bridge.json` really is CryoDB
    (bundle id, file name).
  - The app goes to the Trash or Recycle Bin.
  - CryoDB's data folder is never touched in 1.0.0.
- **Updating itself.** Cryo reads `cryo.json`.
  - The new version is staged under a unique name, and only one update runs at a
    time.
  - The previous AppImage or `Cryo.app` stays until the new one reports that its
    window opened. It is cleaned up on the next start.
  - On Windows, the setup runs silently and keeps the tasks chosen before.

### Without the bridge

The site and the README link Cryo's own installers. Cryo installed by hand imports
CryoDB's data the same way. Covered here:
- anyone who turned the update check off;
- self-built `pacman` and `dpkg` installs.

## Release workflows

Both live in `.github/workflows/` and move to znxr/cryodb with the code. Both sign
with `CRYODB_UPDATE_KEY` from the `release` environment, and only a tag can
publish. A push to a `release-rehearsal/**` branch (release.yml) or a
`bridge-rehearsal/**` branch (bridge.yml) runs everything with a throwaway key
and uploads the result as a workflow artifact instead.

- **`release.yml`** (tags `v1.*` and later):
  - builds the AppImage on Ubuntu 22.04, the disk image on macOS 26 (so the
    Icon Composer icon is compiled in) and the Windows setup;
  - signs `cryo.json` with the three `cryo-*` kinds and writes `SHA256SUMS`;
  - checks the signature against the key in `crates/updater/src/feed.rs`, and
    every artifact's size and checksum, before the release is created;
  - publishes the release as **Latest**.
- **`bridge.yml`** (tag `v0.6.0`, once):
  - builds CryoDB 0.6.0 from the `v0.5.0` tag plus the bridge patch, in the
    three shapes CryoDB's updater expects;
  - signs `latest.json` with protocol 1 and the old kinds, and checks it against
    the key baked into 0.5.0;
  - publishes v0.6.0 **without** marking it Latest.
- The AppImage tool and runtime are pinned and checked by SHA-256
  (`packaging/linux/fetch-appimagetool.sh`), for Cryo and for the bridge.
- On the VPS, `cryo.znxr.dev/cryo.json` answers 302 to
  `github.com/znxr/cryodb/releases/latest/download/cryo.json`. The legacy
  `latest.json` keeps pointing at fixed release URLs, as the stages below say.

## Release order (with the owner's permission, at the end)

1. Everything below passes in the private repository with a throwaway key.
2. The site moves to Cryo:
   - `cryo.znxr.dev` gets a DNS record;
   - the rebranded site (Cryo name and logo) is served there;
   - `cryodb.znxr.dev` redirects every page except the feeds to it.
3. The legacy redirect points at the fixed v0.5.0 URL.
4. Cryo replaces CryoDB in znxr/cryodb.
   - Its main branch then holds only Cryo's code.
   - CryoDB's code stays only in the git history.
   - The repository keeps its name, because cryodb.znxr.dev and every installed
     CryoDB point at it.
   - The v0.4.0 and v0.5.0 tags and releases are never deleted. The bridge is
     built from v0.5.0, and the stop stage and the recovery downloads point at
     those releases.
5. Cryo 1.0.0 and the v0.6.0 bridge are released. Before anything is marked
   final, the job verifies:
   - both manifests' signatures against the key baked into 0.5.0;
   - every artifact's checksum.
6. The owner and early users install Cryo by hand and use it for a while.
7. The legacy redirect points at v0.6.0. If something goes wrong, the
   redirect goes back to v0.5.0.

## Tests

All of these run in the private repository against local feeds, never against
production.

1. **Real binaries, real clicks.**
   - The real 0.4.0 and 0.5.0 artifacts are driven through their GUI, using
     `CRYODB_UPDATE_PUBKEY` and `CRYODB_UPDATE_MANIFEST_URL` (release builds
     honor both) and a throwaway key.
   - Linux runs locally in a headless display. macOS runs in one prepared CI
     run. Windows gets no rehearsal: it has a single CryoDB user.
   - Chain: CryoDB → bridge → Cryo alongside → import → Cryo updates to a test
     1.0.1 → Cryo removes CryoDB.
2. **Each stage of the legacy feed**, including a stale offer clicked after the
   stop.
3. **Data from both versions.**
   - Fixtures written by 0.4.0 and by 0.5.0.
   - A renamed `cryosql` folder, a custom `CRYODB_CONFIG`, and Windows
     `%TEMP%\cryodb`.
   - Unicode names, passwords and AI keys, and history above the cap.
   - CryoDB's folder is compared byte for byte before and after the import.
   - Passwords are checked again after Cryo restarts.
4. **Things that must not break anything.**
   - Tampered manifest, wrong checksum, wrong protocol.
   - No network, low disk, two updates at once, and a folder that can't be
     written to.
   - On Windows: an apostrophe in the path and a locked file. On macOS: an app
     run from Downloads and a non-admin user.
   - Cancelling the Cryo setup, and Cryo already installed.
   - Each case leaves CryoDB working and no half-installed Cryo.
