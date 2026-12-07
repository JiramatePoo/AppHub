# 0009. Apps queue runs in the user window too

Date: 2026-12-07. Status: accepted (amends 0005's split of who changes apps).

## Context
The plan put every install, uninstall and roll back in the admin window. The deploy point 3 self-test showed that winget
refuses a package installed for the user only when it runs elevated: "The package installed for user scope cannot be
uninstalled when running with administrator privileges" (0x8A15007D), for both uninstall and the roll back's uninstall.
Most CLI tools from winget (jq, fd) install per user. Pins were already per user and set from the user window (0005).

## Decision
- The Apps page has the queue in both windows. The user window is the default place: per-user packages work there, and
  winget shows its own UAC prompt for machine-wide installers. The admin window keeps the queue for machine-wide apps.
- 0x8A15007D is `Outcome::UserScope`: the queue says "change it from the normal AppHub window"; Maintenance lists such
  apps as "installed for you only" instead of failing.
- Installed apps with a newer version get "Update to X" (queues `winget install`, which upgrades an installed app).

## Consequences
- A roll back from the user window cannot make a restore point (needs admin); the result says so.
- Maintenance (elevated) never updates per-user apps; the user does that from Apps.
- `--selftest` (debug builds only) runs the admin checks with one UAC prompt; release builds refuse the flag.
