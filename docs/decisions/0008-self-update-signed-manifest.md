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
