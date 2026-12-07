# modules/selfupdate: AppHub's own update

ADR 0008 (+ 2026-12-07 amendments), ADR 0011, docs/PLAN.md C5.9. Safe Rust only. `UpdatePage` (Settings in the user
window): check, then "Update now" sends `selfupdate.<tag>` to the admin helper; `admin_update(tag)` (elevated) checks
GitHub again itself, installs only that newest tag (the helper holds the `Run` mutex for the whole update); then "Restart App Hub" (`restart_requested`). No update from folder.

- `version.rs`: strict `X.Y.Z[-pre]`; a release sorts after its pre-releases.
- `release.rs`: `latest()` = one GitHub API call (`/releases?per_page=20`, 60/hour per address); `pick()` takes the
  newest non-draft release with all three assets whose URLs are inside this repo's download path for that tag.
  Pre-releases count only when the running version is a pre-release. `download()` uses release URLs (no API quota).
- `manifest.rs`: `verify()` = signature (ed25519-compact, `opt_size`) over the exact manifest bytes, then fields,
  size, SHA-256 (Windows CNG), tag == `v`+version, newer than current, Windows build. `render()` = signer's format.
- `swap.rs`: write `.new`, read back, `AppHub.exe` → `AppHub.old.exe`, new in, start check `--post-update`
  (re-registers tasks + uninstall entry), old moved back on any failure. Old exe deleted at the next elevated start.
- `PUBLIC_KEY_HEX` in `lib.rs`; the private key only in Actions secret `APPHUB_SIGNING_KEY` + the owner's offline copy.
- Signing: `tools/keygen` (`new`, `manifest`, `sign` refuses a key not matching `PUBLIC_KEY_HEX`, `verify`);
  `.github/workflows/release.yml` builds with `APPHUB_VERSION` from the tag (`apphub_core::VERSION`).
- Exe budget: dalek in AppHub cost ~67 KB more than ed25519-compact + CNG (measured 2026-12-07).

Last verified: 2026-12-07
