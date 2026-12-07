# 0008. Self-update from public GitHub Releases with an Ed25519-signed manifest, manual check only

Date: 2026-12-07. Status: accepted.

## Context
AppHub must update itself on any PC without a token. An Authenticode certificate costs money, and a self-signed one does not chain to a trusted
root. The repo is public, so no key may ever live in it.

## Decision
- Each release of `JiramatePoo/AppHub` carries `AppHub.exe`, `AppHub.manifest.json` (version, SHA-256 of the exe, minimum Windows build) and
  `AppHub.manifest.sig`.
- AppHub checks only when the user presses **Check for updates**. Never in the background, never in the auto-run.
- Update now runs in the admin window: download over HTTPS (GitHub API, `Accept: application/octet-stream`) into the private admin temp folder,
  verify the signature with the Ed25519 public key built into AppHub (`ed25519-dalek` 2.x, verify only), then the SHA-256, then that the version
  is newer. Any mismatch: nothing replaced.
- Swap: rename the running `AppHub.exe` to `AppHub.old.exe`, move the new one in, run `--post-update`; if its start check fails, move the old
  one back.
- The private key (hex of the 32-byte seed) lives only in GitHub Actions secrets (`APPHUB_SIGNING_KEY`) and an offline backup the user keeps.
  The release workflow creates a draft release, uploads assets, then publishes (immutable releases reject uploads to published releases).

## Consequences
- Lost key: ship one release signed with the old key that carries the new public key.
- Unauthenticated GitHub API limit (60 calls/hour per IP): show "try later".
- If Smart App Control is turned on later, Authenticode signing becomes necessary (separate decision).

## Amendment 2026-12-07 (Step 12)
- Verification uses `ed25519-compact` (`opt_size`) and SHA-256 from Windows CNG instead of `ed25519-dalek` + `sha2`:
  67 KB smaller (exe 1,026,560 → 959,488 bytes; budget 1 MB). The signing tool and the tests keep `ed25519-dalek` 3, so
  signer and verifier are different implementations.
- The check reads `/releases?per_page=20` (not `/releases/latest`): pre-releases are offered only to pre-release builds,
  so test builds update between test releases and v1 builds never see them.
- The admin window repeats the check itself and never acts on what the user window found. "Update from file" takes a
  folder with the three files, read into memory once (the bytes checked are the bytes installed).
- No "Reinstall older version" in v1: older or equal versions are refused (an older build can be installed with
  Install / repair from that exe).
- The start check is `--post-update` (the new exe re-registers the tasks and the uninstall entry), run by the old
  version's admin window; exit code 0 within 2 minutes or the old exe is moved back.

## Amendment 2026-12-07 (ADR 0011)
- The elevated admin helper (no window) installs: the user window sends `selfupdate.<tag>`; the helper repeats the
  GitHub check itself and installs only that tag when it is the newest release and newer than the running version.
  The user window then offers "Restart App Hub" (closes, releases its single-instance name, starts the installed exe).
- "Update from file" is removed: the elevated side would read a user-chosen path. Offline: Install / repair.
- Install and self-update refuse while a maintenance run holds the "Run" mutex.
